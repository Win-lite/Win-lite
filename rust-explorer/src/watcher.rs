use crate::nav::is_wsl_root;
#[cfg(windows)]
use crate::nav::maybe_extended_path;
#[cfg(windows)]
use std::ffi::{c_void, OsStr};
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::thread;
#[cfg(windows)]
use std::time::Instant;

#[cfg(windows)]
use windows::core::{HRESULT, PCWSTR};
#[cfg(windows)]
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_NOTIFY_ENUM_DIR, HANDLE, HWND, LPARAM, WAIT_OBJECT_0,
    WAIT_TIMEOUT, WPARAM,
};
#[cfg(windows)]
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
    FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_CREATION,
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
#[cfg(windows)]
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE,
};
#[cfg(windows)]
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

#[cfg(windows)]
pub const WM_EXPLORER_DIR_CHANGED: u32 = WM_APP + 15;

pub const DEFAULT_DEBOUNCE_MS: u64 = 150;
pub const DEFAULT_MAX_WAIT_MS: u64 = 450;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirChangeEvent {
    pub dir: String,
    pub full_refresh: bool,
}

/// Pure-Rust coalescing debouncer for directory change notifications.
/// Coalesces bursts of events within `debounce_ms` (default 150 ms) while enforcing
/// a `max_wait_ms` ceiling so continuous streams still refresh periodically.
#[derive(Debug, Clone)]
pub struct ChangeDebouncer {
    debounce_ms: u64,
    max_wait_ms: u64,
    first_event_ms: Option<u64>,
    last_event_ms: Option<u64>,
    full_refresh: bool,
}

impl ChangeDebouncer {
    pub fn new(debounce_ms: u64, max_wait_ms: u64) -> Self {
        Self {
            debounce_ms,
            max_wait_ms: max_wait_ms.max(debounce_ms),
            first_event_ms: None,
            last_event_ms: None,
            full_refresh: false,
        }
    }

    pub fn record_change(&mut self, now_ms: u64, overflowed: bool) {
        if self.first_event_ms.is_none() {
            self.first_event_ms = Some(now_ms);
        }
        self.last_event_ms = Some(now_ms);
        if overflowed {
            self.full_refresh = true;
        }
    }

    pub fn next_timeout_ms(&self, now_ms: u64) -> Option<u64> {
        let (first, last) = (self.first_event_ms?, self.last_event_ms?);
        let quiet_deadline = last.saturating_add(self.debounce_ms);
        let hard_deadline = first.saturating_add(self.max_wait_ms);
        let target = quiet_deadline.min(hard_deadline);
        Some(target.saturating_sub(now_ms))
    }

    pub fn should_flush(&self, now_ms: u64) -> bool {
        self.next_timeout_ms(now_ms) == Some(0)
    }

    pub fn take_flush(&mut self) -> Option<bool> {
        self.first_event_ms?;
        let full = self.full_refresh;
        self.first_event_ms = None;
        self.last_event_ms = None;
        self.full_refresh = false;
        Some(full)
    }

    pub fn is_pending(&self) -> bool {
        self.first_event_ms.is_some()
    }
}

/// Normalizes directory paths for watcher deduplication (case-insensitive on Windows).
/// Skips virtual locations (`This PC`, `__THIS_PC__`), WSL roots, and WSL 9P paths.
pub fn normalize_watch_dirs(dirs: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in dirs {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("This PC")
            || trimmed.eq_ignore_ascii_case("__THIS_PC__")
            || is_wsl_root(trimmed)
        {
            continue;
        }
        let mut norm = trimmed.replace('/', "\\");
        let lower = norm.to_ascii_lowercase();
        if lower.starts_with("\\\\wsl.localhost") || lower.starts_with("\\\\wsl$") {
            continue;
        }
        let bytes = norm.as_bytes();
        let is_drive_root =
            bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
        if !is_drive_root {
            norm = norm.trim_end_matches('\\').to_string();
        }
        if norm.is_empty() {
            continue;
        }
        if !out.iter().any(|existing| existing.eq_ignore_ascii_case(&norm)) {
            out.push(norm);
        }
    }
    out
}

#[cfg(windows)]
fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

#[cfg(windows)]
struct OwnedHandle(HANDLE);

#[cfg(windows)]
unsafe impl Send for OwnedHandle {}
#[cfg(windows)]
unsafe impl Sync for OwnedHandle {}

#[cfg(windows)]
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
struct WatcherHandle {
    dir: String,
    stop_event: Arc<OwnedHandle>,
    stop_flag: Arc<AtomicBool>,
    exited: Arc<AtomicBool>,
}

#[cfg(windows)]
impl WatcherHandle {
    fn signal_stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        unsafe {
            if !self.stop_event.0.is_invalid() {
                let _ = SetEvent(self.stop_event.0);
            }
        }
    }
}

#[cfg(windows)]
impl Drop for WatcherHandle {
    fn drop(&mut self) {
        self.signal_stop();
    }
}

#[cfg(windows)]
pub struct DirWatcherManager {
    hwnd_raw: isize,
    watchers: Vec<WatcherHandle>,
}

#[cfg(windows)]
impl DirWatcherManager {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd_raw: hwnd.0 as isize,
            watchers: Vec::new(),
        }
    }

    /// Updates active background `ReadDirectoryChangesW` watchers to match `dirs`.
    /// Existing watchers for unchanged directories remain running uninterrupted.
    pub fn set_watched_dirs(&mut self, dirs: &[String]) {
        self.watchers
            .retain(|w| !w.exited.load(Ordering::Acquire));

        let desired = normalize_watch_dirs(dirs);

        let mut i = 0;
        while i < self.watchers.len() {
            let keep = desired
                .iter()
                .any(|d| d.eq_ignore_ascii_case(&self.watchers[i].dir));
            if !keep {
                let removed = self.watchers.remove(i);
                removed.signal_stop();
            } else {
                i += 1;
            }
        }

        for dir in desired {
            let already = self
                .watchers
                .iter()
                .any(|w| w.dir.eq_ignore_ascii_case(&dir));
            if !already {
                if let Some(handle) = spawn_dir_watcher(self.hwnd_raw, dir) {
                    self.watchers.push(handle);
                }
            }
        }
    }

    pub fn stop_all(&mut self) {
        for w in self.watchers.drain(..) {
            w.signal_stop();
        }
    }
}

#[cfg(windows)]
impl Drop for DirWatcherManager {
    fn drop(&mut self) {
        self.stop_all();
    }
}

#[cfg(windows)]
fn spawn_dir_watcher(hwnd_raw: isize, dir: String) -> Option<WatcherHandle> {
    let raw_event = unsafe { CreateEventW(None, true, false, PCWSTR::null()).ok()? };
    let stop_event = Arc::new(OwnedHandle(raw_event));
    let thread_stop_event = Arc::clone(&stop_event);
    let stop_flag = Arc::new(AtomicBool::new(false));
    let thread_stop_flag = Arc::clone(&stop_flag);
    let exited = Arc::new(AtomicBool::new(false));
    let thread_exited = Arc::clone(&exited);
    let thread_dir = dir.clone();

    thread::spawn(move || {
        run_watcher_loop(
            hwnd_raw,
            thread_dir,
            thread_stop_event,
            thread_stop_flag,
        );
        thread_exited.store(true, Ordering::Release);
    });

    Some(WatcherHandle {
        dir,
        stop_event,
        stop_flag,
        exited,
    })
}

#[cfg(windows)]
fn run_watcher_loop(
    hwnd_raw: isize,
    dir: String,
    stop_event_guard: Arc<OwnedHandle>,
    stop_flag: Arc<AtomicBool>,
) {
    let open_path = maybe_extended_path(&dir);
    let wide = to_wide(&open_path);
    let hdir = unsafe {
        match CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        ) {
            Ok(h) => OwnedHandle(h),
            Err(_) => return,
        }
    };

    let dir_event = unsafe {
        match CreateEventW(None, true, false, PCWSTR::null()) {
            Ok(ev) => OwnedHandle(ev),
            Err(_) => return,
        }
    };

    let stop_event = stop_event_guard.0;
    let mut buf = vec![0u32; 8192]; // 32 KB DWORD-aligned buffer for FILE_NOTIFY_INFORMATION
    let mut overlapped = OVERLAPPED {
        hEvent: dir_event.0,
        ..Default::default()
    };

    let filter = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_ATTRIBUTES
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE
        | FILE_NOTIFY_CHANGE_CREATION;

    let start_epoch = Instant::now();
    let now_ms = || start_epoch.elapsed().as_millis() as u64;
    let mut debouncer = ChangeDebouncer::new(DEFAULT_DEBOUNCE_MS, DEFAULT_MAX_WAIT_MS);
    let mut pending_io = false;

    loop {
        if stop_flag.load(Ordering::SeqCst) {
            break;
        }

        if !pending_io {
            unsafe {
                let _ = ResetEvent(dir_event.0);
                overlapped = OVERLAPPED {
                    hEvent: dir_event.0,
                    ..Default::default()
                };
                let res = ReadDirectoryChangesW(
                    hdir.0,
                    buf.as_mut_ptr() as *mut c_void,
                    (buf.len() * std::mem::size_of::<u32>()) as u32,
                    false,
                    filter,
                    None,
                    Some(&mut overlapped),
                    None,
                );
                match res {
                    Ok(()) => {
                        pending_io = true;
                    }
                    Err(e) if e.code() == HRESULT::from_win32(ERROR_IO_PENDING.0) => {
                        pending_io = true;
                    }
                    Err(e) if e.code() == HRESULT::from_win32(ERROR_NOTIFY_ENUM_DIR.0) => {
                        debouncer.record_change(now_ms(), true);
                    }
                    Err(_) => break,
                }
            }
        }

        let wait_ms = debouncer
            .next_timeout_ms(now_ms())
            .map(|ms| ms.min(u32::MAX as u64) as u32)
            .unwrap_or(INFINITE);

        let handles = [dir_event.0, stop_event];
        let wait_res = unsafe { WaitForMultipleObjects(&handles, false, wait_ms) };

        if wait_res.0 == WAIT_OBJECT_0.0 + 1 {
            break;
        }

        if wait_res == WAIT_OBJECT_0 {
            pending_io = false;
            let mut bytes_transferred = 0u32;
            let ov_res =
                unsafe { GetOverlappedResult(hdir.0, &overlapped, &mut bytes_transferred, false) };
            match ov_res {
                Ok(()) => {
                    let overflowed = bytes_transferred == 0;
                    debouncer.record_change(now_ms(), overflowed);
                }
                Err(e) if e.code() == HRESULT::from_win32(ERROR_NOTIFY_ENUM_DIR.0) => {
                    debouncer.record_change(now_ms(), true);
                }
                Err(_) => break,
            }
        } else if wait_res != WAIT_TIMEOUT {
            break;
        }

        if debouncer.should_flush(now_ms()) {
            if let Some(full_refresh) = debouncer.take_flush() {
                post_dir_changed(HWND(hwnd_raw as *mut c_void), &dir, full_refresh);
            }
        }
    }

    if pending_io {
        unsafe {
            let _ = CancelIoEx(hdir.0, Some(&overlapped));
            let mut drained = 0u32;
            let _ = GetOverlappedResult(hdir.0, &overlapped, &mut drained, true);
        }
    }
    // `dir_event` and `hdir` drop here after pending overlapped I/O is drained.
}

#[cfg(windows)]
fn post_dir_changed(hwnd: HWND, dir: &str, full_refresh: bool) {
    let payload = Box::new(DirChangeEvent {
        dir: dir.to_string(),
        full_refresh,
    });
    let ptr = Box::into_raw(payload);
    unsafe {
        if PostMessageW(hwnd, WM_EXPLORER_DIR_CHANGED, WPARAM(0), LPARAM(ptr as isize)).is_err() {
            drop(Box::from_raw(ptr));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debouncer_coalesces_events_at_150ms() {
        let mut d = ChangeDebouncer::new(150, 450);
        assert!(!d.is_pending());
        assert_eq!(d.next_timeout_ms(0), None);

        d.record_change(100, false);
        assert!(d.is_pending());
        assert_eq!(d.next_timeout_ms(100), Some(150));
        assert!(!d.should_flush(200));

        // Burst event at 200ms pushes quiet deadline to 350ms
        d.record_change(200, false);
        assert_eq!(d.next_timeout_ms(200), Some(150));
        assert!(!d.should_flush(349));
        assert!(d.should_flush(350));

        assert_eq!(d.take_flush(), Some(false));
        assert!(!d.is_pending());
        assert_eq!(d.take_flush(), None);
    }

    #[test]
    fn debouncer_enforces_max_wait_and_overflow_fallback() {
        let mut d = ChangeDebouncer::new(150, 450);
        d.record_change(100, false);
        d.record_change(240, false);
        d.record_change(380, true); // simulates ERROR_NOTIFY_ENUM_DIR overflow
        // Hard deadline is 100 + 450 = 550, even though 380 + 150 = 530
        d.record_change(500, false);
        assert_eq!(d.next_timeout_ms(500), Some(50));
        assert!(d.should_flush(550));
        assert_eq!(d.take_flush(), Some(true));
    }

    #[test]
    fn normalizes_and_deduplicates_watch_dirs() {
        let dirs = vec![
            "This PC".to_string(),
            "__THIS_PC__".to_string(),
            "".to_string(),
            r"\\wsl.localhost".to_string(),
            r"\\wsl.localhost\Ubuntu\home".to_string(),
            r"\\wsl$\Ubuntu".to_string(),
            r"C:\Work\win-lite".to_string(),
            "c:/work/win-lite/".to_string(),
            r"D:\Projects".to_string(),
            r"C:\".to_string(),
        ];
        let norm = normalize_watch_dirs(&dirs);
        assert_eq!(norm, vec![r"C:\Work\win-lite", r"D:\Projects", r"C:\"]);
    }
}
