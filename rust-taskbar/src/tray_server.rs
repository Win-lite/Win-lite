//! Native Win32 `Shell_TrayWnd` + `TrayNotifyWnd` notification icon server.
//!
//! Activates only when `explorer.exe` is not running (i.e. `FindWindowW("Shell_TrayWnd", None)`
//! returns null). Parses `WM_COPYDATA` payloads from `Shell_NotifyIconW` (`dwData == 1`) and
//! `Shell_NotifyIconGetRect` (`dwData == 3`), extracts live `HICON` bitmaps to premultiplied BGRA
//! pixels, emits `NIF_INFO` balloon notifications via an optional callback, and forwards clicks
//! back to owning application windows using version-appropriate `NOTIFYICON_VERSION_4` or legacy
//! message encoding.

use crate::d2d::IconPixels;
use crate::tray::TrayClickKind;
use crate::win_util::{hbitmap_to_pbgra, to_wide};
use parking_lot::Mutex;
use rust_taskbar::config::canonical_app_key;
use rust_taskbar::model::{friendly_app_name, TrayAppEntry, TrayEntrySource};
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    REG_DWORD, REG_SZ,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    FindWindowExW, FindWindowW, GetIconInfo, GetMessageW, GetWindowLongPtrW,
    GetWindowThreadProcessId, IsWindow, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SendMessageTimeoutW, SendNotifyMessageW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, TranslateMessage, ASFW_ANY, CREATESTRUCTW, GWLP_USERDATA,
    HICON, HWND_BROADCAST, HWND_TOPMOST, ICONINFO, MSG, SMTO_ABORTIFHUNG, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_CONTEXTMENU, WM_COPYDATA,
    WM_CREATE, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_NCCREATE, WM_NCDESTROY, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_USER, WNDCLASSEXW, WS_CHILD,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const SHELL_TRAY_MAGIC: u32 = 0x3475_3423;

const COPYDATA_SHELLTRAYDATA: usize = 1;
const COPYDATA_GET_ICON_RECT: usize = 3;

const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETFOCUS: u32 = 3;
const NIM_SETVERSION: u32 = 4;

const NIF_MESSAGE: u32 = 0x0000_0001;
const NIF_ICON: u32 = 0x0000_0002;
const NIF_TIP: u32 = 0x0000_0004;
const NIF_STATE: u32 = 0x0000_0008;
const NIF_INFO: u32 = 0x0000_0010;
const NIF_GUID: u32 = 0x0000_0020;

const NIS_HIDDEN: u32 = 0x0000_0001;

const NIN_SELECT: u32 = WM_USER;
const NOTIFYICON_VERSION_4: u32 = 4;

type BalloonCallback = Box<dyn Fn(String, String, String) + Send + Sync>;

struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

struct IconInfoGuard(ICONINFO);

impl Drop for IconInfoGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.0.hbmColor.is_invalid() && !self.0.hbmColor.0.is_null() {
                let _ = DeleteObject(HBITMAP(self.0.hbmColor.0));
            }
            if !self.0.hbmMask.is_invalid() && !self.0.hbmMask.0.is_null() {
                let _ = DeleteObject(HBITMAP(self.0.hbmMask.0));
            }
        }
    }
}

#[derive(Clone, Debug)]
struct ParsedNotifyIconData {
    dw_message: u32,
    owner_hwnd: isize,
    uid: u32,
    flags: u32,
    callback_msg: u32,
    hicon: isize,
    tip: Option<String>,
    state: u32,
    state_mask: u32,
    info: Option<String>,
    info_title: Option<String>,
    version: Option<u32>,
    guid: Option<[u8; 16]>,
}

#[derive(Clone, Debug)]
struct ParsedGetRectRequest {
    request_code: u32, // 1 = top-left, 2 = bottom-right
    owner_hwnd: isize,
    uid: u32,
    guid: Option<[u8; 16]>,
}

#[derive(Clone, Debug)]
struct ServerIconRecord {
    owner_hwnd: isize,
    uid: u32,
    pid: Option<u32>,
    exe_path: String,
    key: String,
    name: String,
    tooltip: String,
    callback_msg: u32,
    version: u32,
    hidden: bool,
    guid: Option<[u8; 16]>,
    icon_revision: u64,
    icon_cache_key: Option<String>,
    last_balloon: Option<(String, String)>,
}

struct ServerState {
    records: HashMap<(isize, u32), ServerIconRecord>,
    icon_pixels: HashMap<String, Arc<IconPixels>>,
    icon_rects: HashMap<(isize, u32), RECT>,
}

pub struct TrayServer {
    notify_hwnd: AtomicIsize,
    notify_msg: u32,
    server_hwnd: AtomicIsize,
    orig_explorer_tray: AtomicIsize,
    standalone: AtomicBool,
    active: AtomicBool,
    shutdown_done: AtomicBool,
    rev_counter: AtomicU64,
    state: Mutex<ServerState>,
    balloon_cb: Mutex<Option<BalloonCallback>>,
    promoted_hints: Mutex<HashMap<String, bool>>,
}

impl TrayServer {
    /// Starts the `Shell_TrayWnd` notification server in either Standalone Mode (no external
    /// `Shell_TrayWnd`) or Coexistence Proxy Mode (creates a topmost hidden `Shell_TrayWnd` ahead
    /// of `explorer.exe` and transparently forwards non-consumed messages to `orig_explorer_tray`).
    pub fn start(notify_hwnd: HWND, notify_msg: u32) -> Option<Arc<Self>> {
        let orig = find_external_shell_tray_hwnd();
        let standalone = orig.is_none();
        let orig_raw = orig.map(|h| h.0 as isize).unwrap_or(0);
        let hints = load_notify_icon_promoted_hints();

        let server = Arc::new(Self {
            notify_hwnd: AtomicIsize::new(notify_hwnd.0 as isize),
            notify_msg,
            server_hwnd: AtomicIsize::new(0),
            orig_explorer_tray: AtomicIsize::new(orig_raw),
            standalone: AtomicBool::new(standalone),
            active: AtomicBool::new(false),
            shutdown_done: AtomicBool::new(false),
            rev_counter: AtomicU64::new(1),
            state: Mutex::new(ServerState {
                records: HashMap::new(),
                icon_pixels: HashMap::new(),
                icon_rects: HashMap::new(),
            }),
            balloon_cb: Mutex::new(None),
            promoted_hints: Mutex::new(hints),
        });

        let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);
        let thread_server = Arc::clone(&server);

        let spawned = thread::Builder::new()
            .name("rust-taskbar-tray-server".to_string())
            .spawn(move || {
                run_server_loop(thread_server, ready_tx);
            });

        if spawned.is_err() {
            return None;
        }

        match ready_rx.recv() {
            Ok(true) => Some(server),
            _ => None,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub fn is_standalone(&self) -> bool {
        self.standalone.load(Ordering::Acquire)
    }

    /// Re-asserts our `Shell_TrayWnd` proxy at the top of the Z-order so `FindWindowW("Shell_TrayWnd", NULL)`
    /// continues resolving to our proxy ahead of `explorer.exe`'s hidden `Shell_TrayWnd`.
    pub fn ensure_proxy_zorder(&self) {
        if !self.is_active() || self.is_standalone() {
            return;
        }
        let srv_raw = self.server_hwnd.load(Ordering::Acquire);
        if srv_raw == 0 {
            return;
        }
        let srv_hwnd = HWND(srv_raw as *mut c_void);
        let class_w = to_wide("Shell_TrayWnd");
        unsafe {
            let cur = FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()).unwrap_or_default();
            if cur.0 != srv_hwnd.0 {
                let _ = SetWindowPos(
                    srv_hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    /// Cleanly destroys our proxy `Shell_TrayWnd` and broadcasts `TaskbarCreated` when coexisting
    /// with `explorer.exe` so Explorer reclaims all tray icons immediately.
    pub fn shutdown_and_restore(&self) {
        if self.shutdown_done.swap(true, Ordering::AcqRel) {
            return;
        }
        let raw = self.server_hwnd.swap(0, Ordering::AcqRel);
        self.active.store(false, Ordering::Release);
        let orig_raw = self.orig_explorer_tray.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut c_void), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            // Give the server thread a brief beat to destroy the proxy window before rebroadcasting.
            thread::sleep(std::time::Duration::from_millis(40));
        }
        if orig_raw != 0 && unsafe { IsWindow(HWND(orig_raw as *mut c_void)).as_bool() } {
            let msg_name = to_wide("TaskbarCreated");
            unsafe {
                let taskbar_created = RegisterWindowMessageW(PCWSTR(msg_name.as_ptr()));
                if taskbar_created != 0 {
                    let _ = SendNotifyMessageW(HWND_BROADCAST, taskbar_created, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    /// Returns all live, visible server-registered tray entries. Automatically prunes entries
    /// whose owner `HWND` is no longer a valid window.
    pub fn entries(&self) -> Vec<TrayAppEntry> {
        let snapshot: Vec<((isize, u32), ServerIconRecord)> = {
            let st = self.state.lock();
            st.records
                .iter()
                .map(|(k, v)| (*k, v.clone()))
                .collect()
        };

        let mut dead_keys = Vec::new();
        let mut live = Vec::with_capacity(snapshot.len());

        let hints = self.promoted_hints.lock().clone();
        for (map_key, rec) in snapshot {
            let alive = rec.owner_hwnd != 0
                && unsafe { IsWindow(HWND(rec.owner_hwnd as *mut c_void)).as_bool() };
            if !alive {
                dead_keys.push((map_key, rec.icon_cache_key.clone()));
                continue;
            }
            if rec.hidden {
                continue;
            }
            if is_system_shell_tray_icon(&rec.key, &rec.exe_path, &rec.tooltip, &rec.name) {
                continue;
            }
            let display_name = if !rec.tooltip.trim().is_empty() {
                rec.tooltip.trim().to_string()
            } else {
                rec.name.clone()
            };
            let is_promoted = hints
                .get(&rec.key.to_ascii_lowercase())
                .copied()
                .unwrap_or(false);
            live.push(TrayAppEntry {
                key: rec.key,
                name: display_name,
                exe_path: rec.exe_path,
                is_promoted,
                running_pid: rec.pid,
                uid: rec.uid,
                owner_hwnd: rec.owner_hwnd,
                callback_msg: rec.callback_msg,
                version: rec.version,
                uia_runtime_id: None,
                tooltip: rec.tooltip,
                icon_revision: rec.icon_revision,
                source: TrayEntrySource::Server,
            });
        }

        if !dead_keys.is_empty() {
            let mut st = self.state.lock();
            for (k, icon_key) in dead_keys {
                st.records.remove(&k);
                st.icon_rects.remove(&k);
                if let Some(ik) = icon_key {
                    st.icon_pixels.remove(&ik);
                }
            }
        }

        live.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.owner_hwnd.cmp(&b.owner_hwnd))
                .then_with(|| a.uid.cmp(&b.uid))
        });
        live
    }

    pub fn get_icon_pixels(&self, icon_key: &str) -> Option<Arc<IconPixels>> {
        let st = self.state.lock();
        st.icon_pixels.get(icon_key).map(Arc::clone)
    }

    pub fn set_icon_rect(&self, owner_hwnd: isize, uid: u32, rect: RECT) {
        let mut st = self.state.lock();
        st.icon_rects.insert((owner_hwnd, uid), rect);
    }

    pub fn set_balloon_callback(&self, cb: BalloonCallback) {
        let mut guard = self.balloon_cb.lock();
        *guard = Some(cb);
    }

    /// Forwards a user mouse click on a server-managed tray icon back to its owner window.
    /// Uses `NOTIFYICON_VERSION_4` packing when `entry.version >= 4`, else legacy `(uid, msg)`.
    pub fn forward_click(entry: &TrayAppEntry, click: TrayClickKind, cursor_screen: POINT) {
        if entry.owner_hwnd == 0 || entry.callback_msg == 0 {
            return;
        }
        let target = HWND(entry.owner_hwnd as *mut c_void);
        if !unsafe { IsWindow(target).as_bool() } {
            return;
        }

        let allow_pid = entry.running_pid.unwrap_or(ASFW_ANY);
        unsafe {
            let _ = AllowSetForegroundWindow(allow_pid);
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = SetForegroundWindow(target);
        }

        let msgs = click_messages_for(click, entry.version);
        for &msg in msgs {
            let (wparam, lparam) = pack_click_params(entry.uid, msg, entry.version, cursor_screen);
            unsafe {
                let _ = PostMessageW(target, entry.callback_msg, wparam, lparam);
            }
        }
    }

    fn post_updated(&self) {
        let raw = self.notify_hwnd.load(Ordering::Acquire);
        if raw != 0 && self.notify_msg != 0 {
            unsafe {
                let _ = PostMessageW(
                    HWND(raw as *mut c_void),
                    self.notify_msg,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    fn handle_shell_tray_data(&self, data: ParsedNotifyIconData) -> LRESULT {
        let map_key = (data.owner_hwnd, data.uid);

        match data.dw_message {
            NIM_DELETE => {
                let removed = {
                    let mut st = self.state.lock();
                    st.icon_rects.remove(&map_key);
                    let rec = st.records.remove(&map_key);
                    if let Some(ref r) = rec {
                        if let Some(ref old_key) = r.icon_cache_key {
                            st.icon_pixels.remove(old_key);
                        }
                    }
                    rec.is_some()
                };
                if removed {
                    self.post_updated();
                }
                LRESULT(1)
            }
            NIM_SETFOCUS => {
                if data.owner_hwnd != 0 {
                    let target = HWND(data.owner_hwnd as *mut c_void);
                    if unsafe { IsWindow(target).as_bool() } {
                        unsafe {
                            let _ = AllowSetForegroundWindow(ASFW_ANY);
                            let _ = SetForegroundWindow(target);
                        }
                    }
                }
                LRESULT(1)
            }
            NIM_SETVERSION => {
                let changed = {
                    let mut st = self.state.lock();
                    if let Some(rec) = st.records.get_mut(&map_key) {
                        rec.version = data.version.unwrap_or(0);
                        true
                    } else {
                        false
                    }
                };
                LRESULT(i32::from(changed) as isize)
            }
            NIM_ADD | NIM_MODIFY => {
                // Extract Win32 process metadata and HICON pixels BEFORE locking `self.state`.
                let (pid, exe_path) = if data.owner_hwnd != 0 {
                    query_window_process(HWND(data.owner_hwnd as *mut c_void))
                } else {
                    (None, String::new())
                };

                let new_pixels = if (data.flags & NIF_ICON) != 0 && data.hicon != 0 {
                    extract_hicon_pixels(HICON(data.hicon as *mut c_void)).map(Arc::new)
                } else {
                    None
                };

                let mut emit_balloon: Option<(String, String, String)> = None;

                {
                    let mut st_guard = self.state.lock();
                    let st = &mut *st_guard;
                    let prev_old_icon_key = st
                        .records
                        .get(&map_key)
                        .and_then(|r| r.icon_cache_key.clone());

                    let rec = st.records.entry(map_key).or_insert_with(|| {
                        let key = make_tray_key(&exe_path, data.owner_hwnd, data.uid);
                        let name = friendly_app_name(&exe_path, &key);
                        ServerIconRecord {
                            owner_hwnd: data.owner_hwnd,
                            uid: data.uid,
                            pid,
                            exe_path: exe_path.clone(),
                            key,
                            name,
                            tooltip: String::new(),
                            callback_msg: 0,
                            version: 0,
                            hidden: false,
                            guid: None,
                            icon_revision: 0,
                            icon_cache_key: None,
                            last_balloon: None,
                        }
                    });

                    if rec.pid.is_none() && pid.is_some() {
                        rec.pid = pid;
                    }
                    if rec.exe_path.is_empty() && !exe_path.is_empty() {
                        rec.exe_path = exe_path;
                        rec.key = make_tray_key(&rec.exe_path, data.owner_hwnd, data.uid);
                        rec.name = friendly_app_name(&rec.exe_path, &rec.key);
                    }
                    if (data.flags & NIF_MESSAGE) != 0 {
                        rec.callback_msg = data.callback_msg;
                    }
                    if (data.flags & NIF_GUID) != 0 && data.guid.is_some() {
                        rec.guid = data.guid;
                    }
                    if (data.flags & NIF_TIP) != 0 {
                        if let Some(tip) = data.tip {
                            rec.tooltip = tip;
                        }
                    }
                    if (data.flags & NIF_STATE) != 0 && (data.state_mask & NIS_HIDDEN) != 0 {
                        rec.hidden = (data.state & NIS_HIDDEN) != 0;
                    }
                    if let Some(px) = new_pixels {
                        let rev = self.rev_counter.fetch_add(1, Ordering::Relaxed);
                        let cache_key = format!("tray_srv:{}:{}@rev{}", data.owner_hwnd, data.uid, rev);
                        rec.icon_revision = rev;
                        rec.icon_cache_key = Some(cache_key.clone());
                        if let Some(old_k) = prev_old_icon_key {
                            st.icon_pixels.remove(&old_k);
                        }
                        st.icon_pixels.insert(cache_key, px);
                    }
                    if (data.flags & NIF_INFO) != 0 {
                        let title = data.info_title.unwrap_or_default();
                        let body = data.info.unwrap_or_default();
                        if title.is_empty() && body.is_empty() {
                            rec.last_balloon = None;
                        } else {
                            let pair = (title, body);
                            if rec.last_balloon.as_ref() != Some(&pair) {
                                let app_name = if !rec.name.is_empty() {
                                    rec.name.clone()
                                } else if !rec.tooltip.is_empty() {
                                    rec.tooltip.clone()
                                } else {
                                    "System Tray".to_string()
                                };
                                emit_balloon = Some((app_name, pair.0.clone(), pair.1.clone()));
                                rec.last_balloon = Some(pair);
                            }
                        }
                    }
                }

                // Invoke balloon callback outside `self.state` lock.
                if let Some((app_name, title, body)) = emit_balloon {
                    let cb_guard = self.balloon_cb.lock();
                    if let Some(ref cb) = *cb_guard {
                        cb(app_name, title, body);
                    }
                }

                self.post_updated();
                LRESULT(1)
            }
            _ => LRESULT(0),
        }
    }

    fn handle_get_icon_rect(&self, req: ParsedGetRectRequest) -> LRESULT {
        let st = self.state.lock();
        let rect = if req.owner_hwnd != 0 {
            st.icon_rects.get(&(req.owner_hwnd, req.uid)).copied()
        } else if let Some(target_guid) = req.guid {
            st.records
                .iter()
                .find(|(_, r)| r.guid == Some(target_guid))
                .and_then(|(k, _)| st.icon_rects.get(k).copied())
        } else {
            None
        };

        let Some(rc) = rect else {
            return LRESULT(0);
        };

        match req.request_code {
            1 => pack_point_lresult(rc.left, rc.top),
            2 => pack_point_lresult(rc.right, rc.bottom),
            _ => LRESULT(0),
        }
    }
}

impl Drop for TrayServer {
    fn drop(&mut self) {
        self.shutdown_and_restore();
    }
}

fn find_external_shell_tray_hwnd() -> Option<HWND> {
    let class_w = to_wide("Shell_TrayWnd");
    let own_pid = unsafe { GetCurrentProcessId() };
    unsafe {
        let mut prev = HWND::default();
        for _ in 0..16 {
            match FindWindowExW(None, prev, PCWSTR(class_w.as_ptr()), PCWSTR::null()) {
                Ok(h) if !h.0.is_null() => {
                    prev = h;
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(h, Some(&mut pid));
                    if pid != own_pid {
                        return Some(h);
                    }
                }
                _ => break,
            }
        }
    }
    None
}

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

fn load_notify_icon_promoted_hints() -> HashMap<String, bool> {
    let mut map = HashMap::new();
    let subkey_w = to_wide("Control Panel\\NotifyIconSettings");
    let exe_val_w = to_wide("ExecutablePath");
    let prom_val_w = to_wide("IsPromoted");
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_READ,
            &mut root,
        )
        .is_err()
        {
            return map;
        }
        let _root_guard = RegKeyGuard(root);
        let mut idx = 0u32;
        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len = name_buf.len() as u32;
            if RegEnumKeyExW(
                root,
                idx,
                windows::core::PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                windows::core::PWSTR::null(),
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            idx += 1;
            let sub_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            let mut sub_h = HKEY::default();
            if RegOpenKeyExW(
                root,
                PCWSTR(to_wide(&sub_name).as_ptr()),
                0,
                KEY_READ,
                &mut sub_h,
            )
            .is_err()
            {
                continue;
            }
            let _sub_guard = RegKeyGuard(sub_h);
            let mut exe_buf = [0u16; 520];
            let mut exe_sz = (exe_buf.len() * 2) as u32;
            let mut rtype = REG_SZ;
            if RegQueryValueExW(
                sub_h,
                PCWSTR(exe_val_w.as_ptr()),
                None,
                Some(&mut rtype),
                Some(exe_buf.as_mut_ptr() as *mut u8),
                Some(&mut exe_sz),
            )
            .is_ok()
            {
                let u16_n = (exe_sz as usize / 2).min(exe_buf.len());
                let nul = exe_buf[..u16_n].iter().position(|&c| c == 0).unwrap_or(u16_n);
                let exe_path = String::from_utf16_lossy(&exe_buf[..nul]);
                let key = canonical_app_key(&exe_path, None).to_ascii_lowercase();
                if !key.is_empty() {
                    let mut promoted: u32 = 0;
                    let mut prom_sz = size_of::<u32>() as u32;
                    let mut dw_type = REG_DWORD;
                    let is_prom = RegQueryValueExW(
                        sub_h,
                        PCWSTR(prom_val_w.as_ptr()),
                        None,
                        Some(&mut dw_type),
                        Some(&mut promoted as *mut u32 as *mut u8),
                        Some(&mut prom_sz),
                    )
                    .is_ok()
                        && promoted != 0;
                    if is_prom {
                        map.insert(key, true);
                    }
                }
            }
        }
    }
    map
}

unsafe fn forward_to_explorer(server: &TrayServer, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let orig_raw = server.orig_explorer_tray.load(Ordering::Acquire);
    if orig_raw == 0 {
        return LRESULT(0);
    }
    let orig = HWND(orig_raw as *mut c_void);
    if !IsWindow(orig).as_bool() {
        return LRESULT(0);
    }
    let mut result: usize = 0;
    let ok = SendMessageTimeoutW(
        orig,
        msg,
        wparam,
        lparam,
        SMTO_ABORTIFHUNG,
        100,
        Some(&mut result),
    );
    if ok.0 != 0 {
        LRESULT(result as isize)
    } else {
        LRESULT(0)
    }
}

fn is_system_shell_tray_icon(key: &str, exe_path: &str, tooltip: &str, name: &str) -> bool {
    let key_low = key.trim().to_ascii_lowercase();
    const SHELL_HOSTS: &[&str] = &[
        "explorer",
        "rust-explorer",
        "rust-taskbar",
        "shellexperiencehost",
        "startmenuexperiencehost",
        "searchhost",
        "sihost",
        "textinputhost",
        "applicationframehost",
        "runtimebroker",
        "systemsettings",
        "sndvol",
        "sndvol32",
        "batmeter",
        "pnidui",
        "dwm",
        "ctfmon",
    ];
    if SHELL_HOSTS.contains(&key_low.as_str()) {
        return true;
    }
    let exe_low = exe_path.trim().to_ascii_lowercase();
    if exe_low.ends_with("\\explorer.exe") || exe_low == "explorer.exe" {
        return true;
    }
    let tip_low = tooltip.trim().to_ascii_lowercase();
    let name_low = name.trim().to_ascii_lowercase();
    const SYS_TERMS: &[&str] = &[
        "speakers:",
        "headphones:",
        "battery",
        "remaining",
        "plugged in",
        "charging",
        "fully charged",
        "internet access",
        "no internet",
        "input indicator",
        "volume",
    ];
    SYS_TERMS
        .iter()
        .any(|t| tip_low.contains(t) || name_low.contains(t))
}

fn make_tray_key(exe_path: &str, owner_hwnd: isize, uid: u32) -> String {
    let stem = canonical_app_key(exe_path, None);
    if !stem.is_empty() {
        stem
    } else {
        format!("tray_srv:{owner_hwnd}:{uid}")
    }
}

fn query_window_process(hwnd: HWND) -> (Option<u32>, String) {
    unsafe {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return (None, String::new());
        }
        let Ok(hproc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return (Some(pid), String::new());
        };
        let _guard = HandleGuard(hproc);
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        if QueryFullProcessImageNameW(
            hproc,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
            && len > 0
        {
            (Some(pid), String::from_utf16_lossy(&buf[..len as usize]))
        } else {
            (Some(pid), String::new())
        }
    }
}

fn extract_hicon_pixels(hicon: HICON) -> Option<IconPixels> {
    if hicon.0.is_null() {
        return None;
    }
    unsafe {
        let mut ii = ICONINFO::default();
        if GetIconInfo(hicon, &mut ii).is_err() {
            return None;
        }
        let guard = IconInfoGuard(ii);
        if !guard.0.hbmColor.is_invalid() && !guard.0.hbmColor.0.is_null() {
            hbitmap_to_pbgra(guard.0.hbmColor)
        } else if !guard.0.hbmMask.is_invalid() && !guard.0.hbmMask.0.is_null() {
            hbitmap_to_pbgra(guard.0.hbmMask)
        } else {
            None
        }
    }
}

fn pack_point_lresult(x: i32, y: i32) -> LRESULT {
    let lo = (x as i16) as u16 as u32;
    let hi = (y as i16) as u16 as u32;
    LRESULT(((hi << 16) | lo) as isize)
}

fn click_messages_for(click: TrayClickKind, version: u32) -> &'static [u32] {
    if version >= NOTIFYICON_VERSION_4 {
        match click {
            TrayClickKind::Left => &[WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT],
            TrayClickKind::DoubleLeft => &[WM_LBUTTONDBLCLK],
            TrayClickKind::Right => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
            TrayClickKind::Middle => &[WM_MBUTTONDOWN, WM_MBUTTONUP],
        }
    } else if version == 3 {
        match click {
            TrayClickKind::Left => &[WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT],
            TrayClickKind::DoubleLeft => &[WM_LBUTTONDBLCLK],
            TrayClickKind::Right => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
            TrayClickKind::Middle => &[WM_MBUTTONDOWN, WM_MBUTTONUP],
        }
    } else {
        match click {
            TrayClickKind::Left => &[WM_LBUTTONDOWN, WM_LBUTTONUP],
            TrayClickKind::DoubleLeft => &[WM_LBUTTONDBLCLK],
            TrayClickKind::Right => &[WM_RBUTTONDOWN, WM_RBUTTONUP],
            TrayClickKind::Middle => &[WM_MBUTTONDOWN, WM_MBUTTONUP],
        }
    }
}

fn pack_click_params(uid: u32, msg: u32, version: u32, cursor: POINT) -> (WPARAM, LPARAM) {
    if version >= NOTIFYICON_VERSION_4 {
        let x = (cursor.x as i16) as u16 as usize;
        let y = (cursor.y as i16) as u16 as usize;
        let w = WPARAM((y << 16) | x);
        let l = LPARAM((((uid & 0xFFFF) << 16) | (msg & 0xFFFF)) as isize);
        (w, l)
    } else {
        (WPARAM(uid as usize), LPARAM(msg as isize))
    }
}

#[inline]
fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline]
fn read_u64_le(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice = bytes.get(offset..offset + 8)?;
    Some(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn read_utf16_nul(bytes: &[u8], offset: usize, max_chars: usize) -> Option<String> {
    let byte_len = max_chars.checked_mul(2)?;
    let end = offset.checked_add(byte_len)?;
    let slice = bytes.get(offset..end)?;
    let mut u16s = Vec::with_capacity(max_chars);
    for chunk in slice.chunks_exact(2) {
        let ch = u16::from_le_bytes([chunk[0], chunk[1]]);
        if ch == 0 {
            break;
        }
        u16s.push(ch);
    }
    Some(String::from_utf16_lossy(&u16s))
}

fn read_guid(bytes: &[u8], offset: usize) -> Option<[u8; 16]> {
    let slice = bytes.get(offset..offset + 16)?;
    let mut g = [0u8; 16];
    g.copy_from_slice(slice);
    if g.iter().all(|&b| b == 0) {
        None
    } else {
        Some(g)
    }
}

/// Safely parses a `SHELLTRAYDATA` buffer received via `WM_COPYDATA` (`dwData == 1`).
/// Handles both the 32-bit-handle packed IPC layout used by `shell32.dll` (including on 64-bit
/// Windows) and the native 64-bit `NOTIFYICONDATAW` layout. Strictly bounds-checks every read
/// against both `bytes.len()` and `cbSize`.
fn parse_shell_tray_data(bytes: &[u8]) -> Option<ParsedNotifyIconData> {
    if bytes.len() < 12 {
        return None;
    }
    let magic = read_u32_le(bytes, 0)?;
    if magic != SHELL_TRAY_MAGIC {
        return None;
    }
    let dw_message = read_u32_le(bytes, 4)?;
    let nid = &bytes[8..];
    let cb_size = read_u32_le(nid, 0)? as usize;
    if cb_size < 24 || cb_size > nid.len() {
        return None;
    }
    let bounded = &nid[..cb_size];

    // Native x64 NOTIFYICONDATAW sizes: 168 (V1a 64-char tip), 296 (V1b 128-char tip), 968 (V3), 976 (V4).
    // 32-bit packed NOTIFYICONDATAW sizes: 152 (V1a), 280 (V1b), 936 (V2), 952 (V3), 956 (V4).
    let is_native_64 = matches!(cb_size, 168 | 296 | 968 | 976);

    if is_native_64 {
        let owner_hwnd = read_u64_le(bounded, 8)? as isize;
        let uid = read_u32_le(bounded, 16)?;
        let flags = read_u32_le(bounded, 20)?;
        let callback_msg = read_u32_le(bounded, 24)?;
        let hicon = read_u64_le(bounded, 32)? as isize;
        let tip = if cb_size >= 296 {
            read_utf16_nul(bounded, 40, 128)
        } else if cb_size >= 168 {
            read_utf16_nul(bounded, 40, 64)
        } else {
            None
        };
        let state = read_u32_le(bounded, 296).unwrap_or(0);
        let state_mask = read_u32_le(bounded, 300).unwrap_or(0);
        let info = if cb_size >= 816 {
            read_utf16_nul(bounded, 304, 256)
        } else {
            None
        };
        let version = read_u32_le(bounded, 816);
        let info_title = if cb_size >= 948 {
            read_utf16_nul(bounded, 820, 64)
        } else {
            None
        };
        let guid = if cb_size >= 968 {
            read_guid(bounded, 952)
        } else {
            None
        };

        Some(ParsedNotifyIconData {
            dw_message,
            owner_hwnd,
            uid,
            flags,
            callback_msg,
            hicon,
            tip,
            state,
            state_mask,
            info,
            info_title,
            version,
            guid,
        })
    } else {
        // 32-bit packed layout (Windows IPC default across both x86 and x64).
        let owner_hwnd = read_u32_le(bounded, 4)? as i32 as isize;
        let uid = read_u32_le(bounded, 8)?;
        let flags = read_u32_le(bounded, 12)?;
        let callback_msg = read_u32_le(bounded, 16)?;
        let hicon = read_u32_le(bounded, 20)? as usize as isize;
        let tip = if cb_size >= 280 {
            read_utf16_nul(bounded, 24, 128)
        } else if cb_size >= 152 {
            read_utf16_nul(bounded, 24, 64)
        } else {
            None
        };
        let state = read_u32_le(bounded, 280).unwrap_or(0);
        let state_mask = read_u32_le(bounded, 284).unwrap_or(0);
        let info = if cb_size >= 800 {
            read_utf16_nul(bounded, 288, 256)
        } else {
            None
        };
        let version = read_u32_le(bounded, 800);
        let info_title = if cb_size >= 932 {
            read_utf16_nul(bounded, 804, 64)
        } else {
            None
        };
        let guid = if cb_size >= 952 {
            read_guid(bounded, 936)
        } else {
            None
        };

        Some(ParsedNotifyIconData {
            dw_message,
            owner_hwnd,
            uid,
            flags,
            callback_msg,
            hicon,
            tip,
            state,
            state_mask,
            info,
            info_title,
            version,
            guid,
        })
    }
}

/// Safely parses a `TRAY_ICON_GET_RECT` buffer received via `WM_COPYDATA` (`dwData == 3`).
fn parse_get_rect_request(bytes: &[u8]) -> Option<ParsedGetRectRequest> {
    if bytes.len() < 16 {
        return None;
    }
    let magic = read_u32_le(bytes, 0)?;
    if magic != SHELL_TRAY_MAGIC {
        return None;
    }
    let request_code = read_u32_le(bytes, 4)?;
    let id = &bytes[8..];
    let cb_size = read_u32_le(id, 0)? as usize;
    if cb_size < 12 || cb_size > id.len() {
        return None;
    }
    let bounded = &id[..cb_size];

    if cb_size >= 40 {
        let owner_hwnd = read_u64_le(bounded, 8)? as isize;
        let uid = read_u32_le(bounded, 16)?;
        let guid = read_guid(bounded, 20);
        Some(ParsedGetRectRequest {
            request_code,
            owner_hwnd,
            uid,
            guid,
        })
    } else {
        let owner_hwnd = read_u32_le(bounded, 4)? as i32 as isize;
        let uid = read_u32_le(bounded, 8)?;
        let guid = if cb_size >= 28 {
            read_guid(bounded, 12)
        } else {
            None
        };
        Some(ParsedGetRectRequest {
            request_code,
            owner_hwnd,
            uid,
            guid,
        })
    }
}

fn run_server_loop(server: Arc<TrayServer>, ready_tx: mpsc::SyncSender<bool>) {
    let hinst = unsafe { GetModuleHandleW(PCWSTR::null()).unwrap_or_default() };
    let tray_class = to_wide("Shell_TrayWnd");
    let notify_class = to_wide("TrayNotifyWnd");

    unsafe {
        let wc_tray = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(tray_class.as_ptr()),
            ..zeroed()
        };
        let _ = RegisterClassExW(&wc_tray);

        let wc_notify = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(notify_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(notify_class.as_ptr()),
            ..zeroed()
        };
        let _ = RegisterClassExW(&wc_notify);

        // Pass a raw Arc clone into lpCreateParams; reclaimed on WM_NCDESTROY (or below on failure).
        let raw_ctx = Arc::into_raw(Arc::clone(&server)) as *mut c_void;
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE(WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0),
            PCWSTR(tray_class.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            hinst,
            Some(raw_ctx),
        ) {
            Ok(h) if !h.0.is_null() => h,
            _ => {
                // Reclaim raw_ctx since WM_NCDESTROY won't run if CreateWindowExW failed before WM_NCCREATE.
                let _ = Arc::from_raw(raw_ctx as *const TrayServer);
                let _ = ready_tx.send(false);
                return;
            }
        };

        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );

        let _child = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(notify_class.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0),
            0,
            0,
            1,
            1,
            hwnd,
            None,
            hinst,
            None,
        );

        server.server_hwnd.store(hwnd.0 as isize, Ordering::Release);
        server.active.store(true, Ordering::Release);
        let _ = ready_tx.send(true);

        // Notify running tray applications to re-register their icons.
        let msg_name = to_wide("TaskbarCreated");
        let taskbar_created = RegisterWindowMessageW(PCWSTR(msg_name.as_ptr()));
        if taskbar_created != 0 {
            let _ = SendNotifyMessageW(HWND_BROADCAST, taskbar_created, WPARAM(0), LPARAM(0));
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        server.active.store(false, Ordering::Release);
        server.server_hwnd.store(0, Ordering::Release);
    }
}

unsafe extern "system" fn notify_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let cs = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CREATE => LRESULT(0),
        WM_COPYDATA => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const TrayServer;
            if ptr.is_null() || lparam.0 == 0 {
                return LRESULT(0);
            }
            let cds = &*(lparam.0 as *const COPYDATASTRUCT);
            if cds.lpData.is_null() || cds.cbData == 0 {
                return LRESULT(0);
            }
            // Cap copy size defensively against bogus callers.
            let len = (cds.cbData as usize).min(4096);
            let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, len);
            let server = &*ptr;

            match cds.dwData {
                COPYDATA_SHELLTRAYDATA => {
                    if let Some(parsed) = parse_shell_tray_data(bytes) {
                        let _ = server.handle_shell_tray_data(parsed);
                    }
                    // Keep explorer.exe synced in coexistence proxy mode.
                    let _ = forward_to_explorer(server, msg, wparam, lparam);
                    LRESULT(1)
                }
                COPYDATA_GET_ICON_RECT => {
                    let res = if let Some(req) = parse_get_rect_request(bytes) {
                        server.handle_get_icon_rect(req)
                    } else {
                        LRESULT(0)
                    };
                    if res.0 != 0 {
                        res
                    } else {
                        forward_to_explorer(server, msg, wparam, lparam)
                    }
                }
                _ => forward_to_explorer(server, msg, wparam, lparam),
            }
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *const TrayServer;
            if !ptr.is_null() {
                drop(Arc::from_raw(ptr));
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => {
            if msg >= WM_USER {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const TrayServer;
                if !ptr.is_null() {
                    let server = &*ptr;
                    if !server.is_standalone() {
                        return forward_to_explorer(server, msg, wparam, lparam);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_u32(buf: &mut [u8], off: usize, v: u32) {
        buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn write_u64(buf: &mut [u8], off: usize, v: u64) {
        buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }

    fn write_utf16(buf: &mut [u8], off: usize, s: &str) {
        for (i, ch) in s.encode_utf16().enumerate() {
            let p = off + i * 2;
            buf[p..p + 2].copy_from_slice(&ch.to_le_bytes());
        }
    }

    #[test]
    fn parses_32bit_v4_shell_tray_data() {
        let mut buf = vec![0u8; 8 + 956];
        write_u32(&mut buf, 0, SHELL_TRAY_MAGIC);
        write_u32(&mut buf, 4, NIM_ADD);
        let nid = &mut buf[8..];
        write_u32(nid, 0, 956);
        write_u32(nid, 4, 0x1234);
        write_u32(nid, 8, 7);
        write_u32(nid, 12, NIF_MESSAGE | NIF_TIP | NIF_INFO | NIF_STATE);
        write_u32(nid, 16, WM_USER + 42);
        write_u32(nid, 20, 0x5678);
        write_utf16(nid, 24, "Discord");
        write_u32(nid, 280, NIS_HIDDEN);
        write_u32(nid, 284, NIS_HIDDEN);
        write_utf16(nid, 288, "Hello world");
        write_u32(nid, 800, NOTIFYICON_VERSION_4);
        write_utf16(nid, 804, "New Message");

        let parsed = parse_shell_tray_data(&buf).expect("should parse 32-bit V4");
        assert_eq!(parsed.dw_message, NIM_ADD);
        assert_eq!(parsed.owner_hwnd, 0x1234);
        assert_eq!(parsed.uid, 7);
        assert_eq!(parsed.callback_msg, WM_USER + 42);
        assert_eq!(parsed.hicon, 0x5678);
        assert_eq!(parsed.tip.as_deref(), Some("Discord"));
        assert_eq!(parsed.state, NIS_HIDDEN);
        assert_eq!(parsed.info.as_deref(), Some("Hello world"));
        assert_eq!(parsed.info_title.as_deref(), Some("New Message"));
        assert_eq!(parsed.version, Some(NOTIFYICON_VERSION_4));
    }

    #[test]
    fn parses_64bit_v4_shell_tray_data() {
        let mut buf = vec![0u8; 8 + 976];
        write_u32(&mut buf, 0, SHELL_TRAY_MAGIC);
        write_u32(&mut buf, 4, NIM_MODIFY);
        let nid = &mut buf[8..];
        write_u32(nid, 0, 976);
        write_u64(nid, 8, 0x2222);
        write_u32(nid, 16, 99);
        write_u32(nid, 20, NIF_TIP);
        write_u32(nid, 24, WM_USER + 1);
        write_u64(nid, 32, 0x3333);
        write_utf16(nid, 40, "Spotify");

        let parsed = parse_shell_tray_data(&buf).expect("should parse 64-bit V4");
        assert_eq!(parsed.dw_message, NIM_MODIFY);
        assert_eq!(parsed.owner_hwnd, 0x2222);
        assert_eq!(parsed.uid, 99);
        assert_eq!(parsed.hicon, 0x3333);
        assert_eq!(parsed.tip.as_deref(), Some("Spotify"));
    }

    #[test]
    fn rejects_invalid_or_truncated_payloads() {
        assert!(parse_shell_tray_data(&[]).is_none());
        let mut bad_magic = vec![0u8; 8 + 152];
        write_u32(&mut bad_magic, 0, 0xDEAD_BEEF);
        write_u32(&mut bad_magic, 8, 152);
        assert!(parse_shell_tray_data(&bad_magic).is_none());

        let mut too_big = vec![0u8; 8 + 100];
        write_u32(&mut too_big, 0, SHELL_TRAY_MAGIC);
        write_u32(&mut too_big, 8, 956);
        assert!(parse_shell_tray_data(&too_big).is_none());
    }

    #[test]
    fn parses_get_rect_request() {
        let mut buf = vec![0u8; 8 + 28];
        write_u32(&mut buf, 0, SHELL_TRAY_MAGIC);
        write_u32(&mut buf, 4, 1);
        write_u32(&mut buf, 8, 28);
        write_u32(&mut buf, 12, 0x4444);
        write_u32(&mut buf, 16, 12);

        let req = parse_get_rect_request(&buf).expect("should parse get rect");
        assert_eq!(req.request_code, 1);
        assert_eq!(req.owner_hwnd, 0x4444);
        assert_eq!(req.uid, 12);
    }

    #[test]
    fn packs_v4_and_legacy_click_params() {
        let pt = POINT { x: 100, y: 200 };
        let (wv4, lv4) = pack_click_params(5, NIN_SELECT, 4, pt);
        assert_eq!(wv4.0 & 0xFFFF, 100);
        assert_eq!((wv4.0 >> 16) & 0xFFFF, 200);
        assert_eq!((lv4.0 as usize) & 0xFFFF, NIN_SELECT as usize);
        assert_eq!(((lv4.0 as usize) >> 16) & 0xFFFF, 5);

        let (wleg, lleg) = pack_click_params(5, WM_LBUTTONUP, 0, pt);
        assert_eq!(wleg.0, 5);
        assert_eq!(lleg.0, WM_LBUTTONUP as isize);
    }
}
