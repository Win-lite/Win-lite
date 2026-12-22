//! Unified system tray manager supporting both standalone `TrayServer` mode (when `explorer.exe`
//! is absent) and coexistence discovery mode (UIA + `HKCU\Control Panel\NotifyIconSettings`).

use crate::d2d::IconPixels;
use crate::sys_info::activate_tray_app;
use crate::tray_server::TrayServer;
use crate::win_util::{send_single_key, send_win_key_combo, to_wide};
use parking_lot::Mutex;
use rust_taskbar::config::{canonical_app_key, Config, TrayMode, TrayPrefs};
use rust_taskbar::model::{friendly_app_name, partition_tray_entries, TrayAppEntry, TrayEntrySource};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{Interface, PCWSTR, PWSTR, VARIANT};
use windows::Win32::Foundation::{BOOL, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    SAFEARRAY,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    REG_DWORD, REG_SZ,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    TreeScope_Descendants, UIA_ButtonControlTypeId, UIA_ControlTypePropertyId,
    UIA_InvokePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_SPACE;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, ShowWindow,
    SW_HIDE, SW_SHOW, WM_CLOSE,
};

const SHELL_HOSTS: &[&str] = &[
    "explorer",
    "rust-explorer",
    "rust-taskbar",
    "shellexperiencehost",
    "startmenuexperiencehost",
    "searchhost",
    "textinputhost",
    "applicationframehost",
    "runtimebroker",
    "systemsettings",
    "sihost",
    "dwm",
    "ctfmon",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayClickKind {
    Left,
    DoubleLeft,
    Right,
    Middle,
}

#[derive(Debug, Clone)]
pub enum TrayClickOutcome {
    Handled,
    ShowContextMenu(TrayAppEntry),
}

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

struct ComInitGuard(bool);

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

#[link(name = "oleaut32")]
extern "system" {
    fn SafeArrayGetElement(psa: *mut SAFEARRAY, rg_indices: *const i32, pv: *mut c_void) -> i32;
    fn SafeArrayDestroy(psa: *mut SAFEARRAY) -> i32;
}

struct SafeArrayGuard(*mut SAFEARRAY);

impl Drop for SafeArrayGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = SafeArrayDestroy(self.0);
            }
        }
    }
}

static MONOTONIC_EPOCH: OnceLock<Instant> = OnceLock::new();
static SUPPRESS_HIDE_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

fn monotonic_now_ms() -> u64 {
    let epoch = MONOTONIC_EPOCH.get_or_init(Instant::now);
    epoch.elapsed().as_millis() as u64
}

pub fn suppress_native_hide_for(ms: u64) {
    let until = monotonic_now_ms().saturating_add(ms);
    let mut cur = SUPPRESS_HIDE_UNTIL_MS.load(Ordering::Acquire);
    while until > cur {
        match SUPPRESS_HIDE_UNTIL_MS.compare_exchange_weak(
            cur,
            until,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break,
            Err(actual) => cur = actual,
        }
    }
}

pub fn is_native_hide_suppressed() -> bool {
    monotonic_now_ms() < SUPPRESS_HIDE_UNTIL_MS.load(Ordering::Acquire)
}

pub struct TrayManager {
    notify_hwnd: AtomicIsize,
    tray_updated_msg: u32,
    server: Option<Arc<TrayServer>>,
    coexistence_cache: Arc<Mutex<Vec<TrayAppEntry>>>,
    refresh_in_flight: Arc<AtomicBool>,
}

impl TrayManager {
    /// Creates a new `TrayManager`. Starts `TrayServer` in Standalone Mode (when `explorer.exe`
    /// is absent) or Coexistence Proxy Mode (whenever `cfg.tray_mode != TrayMode::NativeOverflow`),
    /// and schedules an initial coexistence scan on a background thread when Explorer is running.
    pub fn new(notify_hwnd: HWND, tray_updated_msg: u32, cfg: &Config) -> Arc<Self> {
        let server = if cfg.tray_mode != TrayMode::NativeOverflow {
            TrayServer::start(notify_hwnd, tray_updated_msg)
        } else {
            None
        };
        let mgr = Arc::new(Self {
            notify_hwnd: AtomicIsize::new(notify_hwnd.0 as isize),
            tray_updated_msg,
            server,
            coexistence_cache: Arc::new(Mutex::new(Vec::new())),
            refresh_in_flight: Arc::new(AtomicBool::new(false)),
        });

        if !mgr.is_standalone_server() {
            mgr.refresh_async();
        }
        mgr
    }

    pub fn is_standalone_server(&self) -> bool {
        self.server
            .as_ref()
            .map(|s| s.is_active() && s.is_standalone())
            .unwrap_or(false)
    }

    pub fn ensure_proxy_zorder(&self) {
        if let Some(ref srv) = self.server {
            srv.ensure_proxy_zorder();
        }
    }

    pub fn shutdown(&self) {
        if let Some(ref srv) = self.server {
            srv.shutdown_and_restore();
        }
    }

    pub fn set_balloon_callback(&self, cb: Box<dyn Fn(String, String, String) + Send + Sync>) {
        if let Some(ref srv) = self.server {
            srv.set_balloon_callback(cb);
        }
    }

    /// Triggers an asynchronous coexistence scan (UIA + `NotifyIconSettings`) on a background
    /// thread and posts `tray_updated_msg` to `notify_hwnd`. Concurrent calls are coalesced.
    pub fn refresh_async(&self) {
        if self.is_standalone_server() {
            return;
        }
        if self
            .refresh_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        let cache = Arc::clone(&self.coexistence_cache);
        let in_flight = Arc::clone(&self.refresh_in_flight);
        let notify_raw = self.notify_hwnd.load(Ordering::Acquire);
        let msg = self.tray_updated_msg;

        let spawned = thread::Builder::new()
            .name("rust-taskbar-tray-scan".to_string())
            .spawn(move || {
                let entries = scan_coexistence_tray();
                {
                    let mut guard = cache.lock();
                    *guard = entries;
                }
                in_flight.store(false, Ordering::Release);
                if notify_raw != 0 && msg != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(notify_raw as *mut c_void),
                            msg,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });

        if spawned.is_err() {
            self.refresh_in_flight.store(false, Ordering::Release);
        }
    }

    pub fn all_entries(&self) -> Vec<TrayAppEntry> {
        let mut out = if let Some(ref srv) = self.server {
            if srv.is_active() {
                srv.entries()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        if !self.is_standalone_server() {
            let coex = self.coexistence_cache.lock().clone();
            let server_keys: HashSet<String> =
                out.iter().map(|e| e.key.to_ascii_lowercase()).collect();
            let server_pids: HashSet<u32> = out.iter().filter_map(|e| e.running_pid).collect();
            for entry in coex {
                let key_low = entry.key.to_ascii_lowercase();
                let pid_dup = entry
                    .running_pid
                    .map(|p| server_pids.contains(&p))
                    .unwrap_or(false);
                if !server_keys.contains(&key_low) && !pid_dup {
                    out.push(entry);
                }
            }
        }

        out.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.owner_hwnd.cmp(&b.owner_hwnd))
                .then_with(|| a.uid.cmp(&b.uid))
        });
        out
    }

    pub fn promoted_entries(&self, cfg: &Config, prefs: &TrayPrefs) -> Vec<TrayAppEntry> {
        let all = self.all_entries();
        let (promoted, _) = partition_tray_entries(
            &all,
            prefs,
            cfg.max_promoted_tray_icons,
            cfg.show_promoted_tray_icons,
        );
        promoted
    }

    pub fn overflow_entries(&self, cfg: &Config, prefs: &TrayPrefs) -> Vec<TrayAppEntry> {
        let all = self.all_entries();
        let (_, overflow) = partition_tray_entries(
            &all,
            prefs,
            cfg.max_promoted_tray_icons,
            cfg.show_promoted_tray_icons,
        );
        overflow
    }

    /// Returns `(cache_key, pixels)` for live icons managed by `TrayServer`. Returns `None` for
    /// coexistence entries so the UI falls back to `AsyncIconStore`.
    pub fn get_live_icon_pixels(&self, entry: &TrayAppEntry) -> Option<(String, Arc<IconPixels>)> {
        if entry.source != TrayEntrySource::Server || entry.icon_revision == 0 {
            return None;
        }
        let srv = self.server.as_ref()?;
        let key = format!(
            "tray_srv:{}:{}@rev{}",
            entry.owner_hwnd, entry.uid, entry.icon_revision
        );
        let px = srv.get_icon_pixels(&key)?;
        Some((key, px))
    }

    pub fn report_icon_rect(&self, entry: &TrayAppEntry, screen_rect: RECT) {
        if entry.source == TrayEntrySource::Server {
            if let Some(ref srv) = self.server {
                srv.set_icon_rect(entry.owner_hwnd, entry.uid, screen_rect);
            }
        }
    }

    pub fn dispatch_click(
        &self,
        _bar_hwnd: HWND,
        entry: &TrayAppEntry,
        click: TrayClickKind,
        cursor_screen: POINT,
    ) -> TrayClickOutcome {
        if entry.source == TrayEntrySource::Server {
            TrayServer::forward_click(entry, click, cursor_screen);
            return TrayClickOutcome::Handled;
        }

        if click == TrayClickKind::Right {
            return TrayClickOutcome::ShowContextMenu(entry.clone());
        }

        if entry.source == TrayEntrySource::Uia
            && matches!(click, TrayClickKind::Left | TrayClickKind::DoubleLeft)
        {
            if let Some(runtime_id) = entry.uia_runtime_id.clone() {
                let fallback_pid = entry.running_pid;
                let fallback_exe = entry.exe_path.clone();
                let _ = thread::Builder::new()
                    .name("rust-taskbar-uia-invoke".to_string())
                    .spawn(move || {
                        if !invoke_uia_button_by_runtime_id(&runtime_id) {
                            activate_tray_app(fallback_pid, &fallback_exe);
                        }
                    });
                return TrayClickOutcome::Handled;
            }
        }

        let pid = entry.running_pid;
        let exe = entry.exe_path.clone();
        let _ = thread::Builder::new()
            .name("rust-taskbar-tray-activate".to_string())
            .spawn(move || {
                activate_tray_app(pid, &exe);
            });
        TrayClickOutcome::Handled
    }

    /// Opens the native Windows tray overflow popup cleanly while minimizing taskbar flashing.
    /// If the overflow window is already open, leaves it alone or dismisses naturally via focus.
    pub fn open_native_tray_overflow_clean(_bar_hwnd: HWND, _bar_rect: RECT, hide_native: bool) {
        if find_visible_overflow_hwnd().is_some() {
            return;
        }

        suppress_native_hide_for(12000);
        let _ = thread::Builder::new()
            .name("rust-taskbar-native-overflow".to_string())
            .spawn(move || {
                let tray_hwnd = find_window_by_class("Shell_TrayWnd");
                let was_hidden = hide_native
                    && tray_hwnd
                        .map(|h| !unsafe { IsWindowVisible(h).as_bool() })
                        .unwrap_or(false);

                let invoked_via_uia = open_native_overflow_popup(tray_hwnd, was_hidden);

                if was_hidden {
                    if let Some(h) = tray_hwnd {
                        let appear_deadline = Instant::now() + Duration::from_millis(if invoked_via_uia { 250 } else { 600 });
                        let mut overflow_seen = false;
                        while Instant::now() < appear_deadline {
                            if find_visible_overflow_hwnd().is_some() {
                                overflow_seen = true;
                                break;
                            }
                            thread::sleep(Duration::from_millis(20));
                        }

                        if overflow_seen {
                            let close_deadline = Instant::now() + Duration::from_secs(12);
                            unsafe {
                                let _ = ShowWindow(h, SW_HIDE);
                            }
                            while Instant::now() < close_deadline {
                                if find_visible_overflow_hwnd().is_none() {
                                    break;
                                }
                                thread::sleep(Duration::from_millis(80));
                            }
                        }

                        unsafe {
                            let _ = ShowWindow(h, SW_HIDE);
                        }
                    }
                }
            });
    }

    /// Cleanly posts `WM_CLOSE` to top-level windows belonging to `pid` (never hard-kills).
    pub fn close_tray_app(pid: Option<u32>) {
        let Some(target_pid) = pid else {
            return;
        };
        if target_pid == 0 {
            return;
        }

        struct CloseCtx {
            pid: u32,
            hwnds: Vec<isize>,
        }

        unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut CloseCtx);
            let mut p = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut p));
            if p == ctx.pid {
                ctx.hwnds.push(hwnd.0 as isize);
            }
            BOOL(1)
        }

        let mut ctx = CloseCtx {
            pid: target_pid,
            hwnds: Vec::new(),
        };
        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut _ as isize));
        }

        for raw in ctx.hwnds {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut c_void), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

fn find_window_by_class(class: &str) -> Option<HWND> {
    let w = to_wide(class);
    unsafe {
        match FindWindowW(PCWSTR(w.as_ptr()), PCWSTR::null()) {
            Ok(h) if !h.0.is_null() => Some(h),
            _ => None,
        }
    }
}

fn find_visible_overflow_hwnd() -> Option<HWND> {
    for cls in [
        "TopLevelWindowForOverflowXamlIsland",
        "NotifyIconOverflowWindow",
    ] {
        if let Some(h) = find_window_by_class(cls) {
            if unsafe { IsWindowVisible(h).as_bool() } {
                return Some(h);
            }
        }
    }
    None
}

fn scan_coexistence_tray() -> Vec<TrayAppEntry> {
    let mut entries = discover_notify_icon_settings_all();
    let uia_buttons = enumerate_uia_tray_buttons();

    let mut matched_reg = HashSet::new();

    for btn in uia_buttons {
        let btn_low = btn.name.trim().to_ascii_lowercase();
        if btn_low.is_empty() {
            continue;
        }

        // Try matching against registry entries by tooltip or app name.
        let match_idx = entries.iter().enumerate().position(|(idx, e)| {
            if matched_reg.contains(&idx) {
                return false;
            }
            let tip_low = e.tooltip.trim().to_ascii_lowercase();
            let name_low = e.name.trim().to_ascii_lowercase();
            let key_low = e.key.trim().to_ascii_lowercase();
            (!tip_low.is_empty() && (tip_low == btn_low || btn_low.contains(&tip_low) || tip_low.contains(&btn_low)))
                || (!name_low.is_empty() && (name_low == btn_low || btn_low.contains(&name_low)))
                || (!key_low.is_empty() && btn_low.contains(&key_low))
        });

        if let Some(idx) = match_idx {
            matched_reg.insert(idx);
            let e = &mut entries[idx];
            e.source = TrayEntrySource::Uia;
            e.uia_runtime_id = Some(btn.runtime_id);
            if e.tooltip.trim().is_empty() {
                e.tooltip = btn.name.clone();
            }
            if e.name.trim().is_empty() {
                e.name = btn.name;
            }
        } else {
            let key = normalize_uia_key(&btn.name);
            if !SHELL_HOSTS.contains(&key.as_str()) {
                entries.push(TrayAppEntry {
                    key,
                    name: btn.name.clone(),
                    exe_path: String::new(),
                    is_promoted: btn.from_shell_tray_bar,
                    running_pid: None,
                    uid: 0,
                    owner_hwnd: 0,
                    callback_msg: 0,
                    version: 0,
                    uia_runtime_id: Some(btn.runtime_id),
                    tooltip: btn.name,
                    icon_revision: 0,
                    source: TrayEntrySource::Uia,
                });
            }
        }
    }

    entries.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    entries
}

struct UiaTrayButton {
    name: String,
    runtime_id: Vec<i32>,
    from_shell_tray_bar: bool,
}

fn is_chrome_button_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    if low.is_empty() {
        return true;
    }
    const EXACT_CHROME: &[&str] = &[
        "start",
        "search",
        "task view",
        "widgets",
        "show desktop",
        "show hidden icons",
        "notification chevron",
        "hide hidden icons",
        "system tray",
        "clock",
        "action center",
        "notification center",
        "notifications",
        "control center",
        "quick settings",
        "touch keyboard",
        "copilot",
        "chat",
        "teams",
        "pen menu",
        "virtual touchpad",
    ];
    if EXACT_CHROME.contains(&low.as_str()) {
        return true;
    }
    const SUBSTRING_CHROME: &[&str] = &[
        "internet access",
        "no internet",
        "speakers:",
        "headphones:",
        "volume",
        "battery status",
        "fully charged",
        "remaining",
        "input indicator",
        "keyboard layout",
        "system clock",
        "notification chevron",
        "show hidden icons",
        "pinned by",
        "new notification",
        "no new notifications",
        "do not disturb",
        "focus assist",
        "network ",
        "wi-fi",
        "ethernet",
        "airplane mode",
        "microphone",
    ];
    SUBSTRING_CHROME.iter().any(|s| low.contains(s))
}

fn normalize_uia_key(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .take_while(|c| !matches!(c, '-' | '–' | '—' | '(' | '\n' | '\r'))
        .collect();
    let trimmed = cleaned.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        name.trim().to_ascii_lowercase()
    } else {
        trimmed
    }
}

fn extract_runtime_id(elem: &IUIAutomationElement) -> Option<Vec<i32>> {
    unsafe {
        let sa = elem.GetRuntimeId().ok()?;
        let _guard = SafeArrayGuard(sa);
        if sa.is_null() {
            return None;
        }
        let rgsabound = (*sa).rgsabound[0];
        let count = rgsabound.cElements as usize;
        if count == 0 || count > 32 {
            return None;
        }
        let mut out = Vec::with_capacity(count);
        let lbound = rgsabound.lLbound;
        for i in 0..count {
            let idx = lbound + i as i32;
            let mut val: i32 = 0;
            if SafeArrayGetElement(sa, &idx, &mut val as *mut i32 as *mut c_void) < 0 {
                return None;
            }
            out.push(val);
        }
        Some(out)
    }
}

fn is_valid_shell_tray_notify_item(auto_id: &str, class_name: &str) -> bool {
    let aid_low = auto_id.trim().to_ascii_lowercase();
    let cls_low = class_name.trim().to_ascii_lowercase();
    if cls_low.starts_with("taskbar.")
        || matches!(
            cls_low.as_str(),
            "togglebutton"
                | "systemtray.omnibutton"
                | "systemtray.showdesktopbutton"
                | "systemtray.normalbutton"
        )
        || aid_low.starts_with("appid:")
        || matches!(
            aid_low.as_str(),
            "startbutton" | "taskviewbutton" | "systemtrayicon"
        )
    {
        return false;
    }
    aid_low == "notifyitemicon" || cls_low.contains("notifyicon")
}

fn invoke_show_hidden_icons_via_uia() -> bool {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let _com = ComInitGuard(com_ok);
    let Ok(auto) =
        (unsafe { CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) })
    else {
        return false;
    };
    let Some(hwnd) = find_window_by_class("Shell_TrayWnd") else {
        return false;
    };
    let Ok(root) = (unsafe { auto.ElementFromHandle(hwnd) }) else {
        return false;
    };
    let Ok(cond) = (unsafe { auto.CreateTrueCondition() }) else {
        return false;
    };
    let Ok(arr) = (unsafe { root.FindAll(TreeScope_Descendants, &cond) }) else {
        return false;
    };
    let len = unsafe { arr.Length().unwrap_or(0) };
    for i in 0..len {
        let Ok(elem) = (unsafe { arr.GetElement(i) }) else {
            continue;
        };
        let name = unsafe { elem.CurrentName().map(|b| b.to_string()).unwrap_or_default() };
        let low = name.trim().to_ascii_lowercase();
        if low == "show hidden icons" || low == "notification chevron" {
            if let Ok(unk) = unsafe { elem.GetCurrentPattern(UIA_InvokePatternId) } {
                if let Ok(inv) = unk.cast::<IUIAutomationInvokePattern>() {
                    if unsafe { inv.Invoke().is_ok() } {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn open_native_overflow_popup(tray_hwnd: Option<HWND>, was_hidden: bool) -> bool {
    if find_visible_overflow_hwnd().is_some() {
        return true;
    }
    if invoke_show_hidden_icons_via_uia() {
        let wait_deadline = Instant::now() + Duration::from_millis(120);
        while Instant::now() < wait_deadline {
            if find_visible_overflow_hwnd().is_some() {
                return true;
            }
            thread::sleep(Duration::from_millis(15));
        }
    }
    if was_hidden {
        if let Some(h) = tray_hwnd {
            unsafe {
                let _ = ShowWindow(h, SW_SHOW);
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
    send_win_key_combo(b'B' as u16);
    thread::sleep(Duration::from_millis(45));
    send_single_key(VK_SPACE);
    false
}

fn enumerate_uia_tray_buttons() -> Vec<UiaTrayButton> {
    let mut out = Vec::new();
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let _com = ComInitGuard(com_ok);

    let Ok(auto) = (unsafe { CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }) else {
        return out;
    };

    let targets: &[(&str, bool)] = &[
        ("Shell_TrayWnd", true),
        ("TopLevelWindowForOverflowXamlIsland", false),
        ("NotifyIconOverflowWindow", false),
    ];

    let mut seen_ids: HashSet<Vec<i32>> = HashSet::new();

    for &(class_name, is_bar) in targets {
        let Some(hwnd) = find_window_by_class(class_name) else {
            continue;
        };
        // Only scan overflow windows when currently visible.
        if !is_bar && !unsafe { IsWindowVisible(hwnd).as_bool() } {
            continue;
        }
        let Ok(root) = (unsafe { auto.ElementFromHandle(hwnd) }) else {
            continue;
        };
        let btn_var = VARIANT::from(UIA_ButtonControlTypeId.0);
        let Ok(cond) = (unsafe { auto.CreatePropertyCondition(UIA_ControlTypePropertyId, &btn_var) }) else {
            continue;
        };
        let Ok(arr) = (unsafe { root.FindAll(TreeScope_Descendants, &cond) }) else {
            continue;
        };
        let len = unsafe { arr.Length().unwrap_or(0) };
        for i in 0..len {
            let Ok(elem) = (unsafe { arr.GetElement(i) }) else {
                continue;
            };
            if is_bar {
                let auto_id = unsafe {
                    elem.CurrentAutomationId()
                        .map(|b| b.to_string())
                        .unwrap_or_default()
                };
                let elem_cls = unsafe {
                    elem.CurrentClassName()
                        .map(|b| b.to_string())
                        .unwrap_or_default()
                };
                if !is_valid_shell_tray_notify_item(&auto_id, &elem_cls) {
                    continue;
                }
            }
            let name = unsafe { elem.CurrentName().map(|b| b.to_string()).unwrap_or_default() };
            let trimmed = name.trim();
            if is_chrome_button_name(trimmed) {
                continue;
            }
            let Some(runtime_id) = extract_runtime_id(&elem) else {
                continue;
            };
            if seen_ids.insert(runtime_id.clone()) {
                out.push(UiaTrayButton {
                    name: trimmed.to_string(),
                    runtime_id,
                    from_shell_tray_bar: is_bar,
                });
            }
        }
    }

    out
}

fn invoke_uia_button_by_runtime_id(target_id: &[i32]) -> bool {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let _com = ComInitGuard(com_ok);

    let Ok(auto) = (unsafe { CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }) else {
        return false;
    };

    for class_name in [
        "Shell_TrayWnd",
        "TopLevelWindowForOverflowXamlIsland",
        "NotifyIconOverflowWindow",
    ] {
        let Some(hwnd) = find_window_by_class(class_name) else {
            continue;
        };
        let Ok(root) = (unsafe { auto.ElementFromHandle(hwnd) }) else {
            continue;
        };
        let btn_var = VARIANT::from(UIA_ButtonControlTypeId.0);
        let Ok(cond) = (unsafe { auto.CreatePropertyCondition(UIA_ControlTypePropertyId, &btn_var) }) else {
            continue;
        };
        let Ok(arr) = (unsafe { root.FindAll(TreeScope_Descendants, &cond) }) else {
            continue;
        };
        let len = unsafe { arr.Length().unwrap_or(0) };
        for i in 0..len {
            let Ok(elem) = (unsafe { arr.GetElement(i) }) else {
                continue;
            };
            if let Some(id) = extract_runtime_id(&elem) {
                if id == target_id {
                    if let Ok(unk) = unsafe { elem.GetCurrentPattern(UIA_InvokePatternId) } {
                        if let Ok(inv) = unk.cast::<IUIAutomationInvokePattern>() {
                            return unsafe { inv.Invoke().is_ok() };
                        }
                    }
                }
            }
        }
    }
    false
}

fn running_processes_by_stem() -> HashMap<String, (u32, String)> {
    let mut map = HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return map;
        };
        let _guard = HandleGuard(snap);
        let mut pe: PROCESSENTRY32W = zeroed();
        pe.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut pe).is_ok() {
            loop {
                let nul = pe
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.szExeFile.len());
                let exe = String::from_utf16_lossy(&pe.szExeFile[..nul]);
                let key = canonical_app_key(&exe, None);
                map.entry(key).or_insert((pe.th32ProcessID, exe));
                if Process32NextW(snap, &mut pe).is_err() {
                    break;
                }
            }
        }
    }
    map
}

/// Scans `HKCU\Control Panel\NotifyIconSettings` intersected with running processes.
/// Skips non-promoted entries that already have a visible taskbar window so the tray stays clean,
/// while keeping promoted icons and true background tray apps.
fn discover_notify_icon_settings_all() -> Vec<TrayAppEntry> {
    let running = running_processes_by_stem();
    let visible_app_keys: HashSet<String> =
        crate::window_tracker::enumerate_taskbar_windows(std::process::id(), &HashSet::new())
            .into_iter()
            .map(|w| w.app_key.to_ascii_lowercase())
            .collect();
    let mut out = Vec::new();
    let subkey_w = to_wide("Control Panel\\NotifyIconSettings");
    let exe_val_w = to_wide("ExecutablePath");
    let tip_val_w = to_wide("InitialTooltip");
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
            return out;
        }
        let _root_guard = RegKeyGuard(root);

        let mut idx = 0u32;
        let mut seen = HashSet::new();
        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len = name_buf.len() as u32;
            if RegEnumKeyExW(
                root,
                idx,
                PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                PWSTR::null(),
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
            let exe_path = if RegQueryValueExW(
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
                let nul = exe_buf[..u16_n]
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(u16_n);
                String::from_utf16_lossy(&exe_buf[..nul])
            } else {
                String::new()
            };

            if exe_path.is_empty() {
                continue;
            }

            let key = canonical_app_key(&exe_path, None);
            if key.is_empty() || SHELL_HOSTS.contains(&key.as_str()) {
                continue;
            }

            let Some((pid, _)) = running.get(&key) else {
                continue;
            };
            if !seen.insert(key.clone()) {
                continue;
            }

            let mut tip_buf = [0u16; 256];
            let mut tip_sz = (tip_buf.len() * 2) as u32;
            let tooltip = if RegQueryValueExW(
                sub_h,
                PCWSTR(tip_val_w.as_ptr()),
                None,
                Some(&mut rtype),
                Some(tip_buf.as_mut_ptr() as *mut u8),
                Some(&mut tip_sz),
            )
            .is_ok()
            {
                let u16_n = (tip_sz as usize / 2).min(tip_buf.len());
                let nul = tip_buf[..u16_n]
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(u16_n);
                String::from_utf16_lossy(&tip_buf[..nul]).trim().to_string()
            } else {
                String::new()
            };

            let mut promoted: u32 = 0;
            let mut prom_sz = size_of::<u32>() as u32;
            let mut dw_type = REG_DWORD;
            let is_promoted = RegQueryValueExW(
                sub_h,
                PCWSTR(prom_val_w.as_ptr()),
                None,
                Some(&mut dw_type),
                Some(&mut promoted as *mut u32 as *mut u8),
                Some(&mut prom_sz),
            )
            .is_ok()
                && promoted != 0;

            if !is_promoted && visible_app_keys.contains(&key.to_ascii_lowercase()) {
                continue;
            }

            let friendly = friendly_app_name(&exe_path, &key);
            let final_tooltip = if !tooltip.is_empty() {
                tooltip
            } else {
                friendly.clone()
            };

            out.push(TrayAppEntry {
                key,
                name: friendly,
                exe_path,
                is_promoted,
                running_pid: Some(*pid),
                uid: 0,
                owner_hwnd: 0,
                callback_msg: 0,
                version: 0,
                uia_runtime_id: None,
                tooltip: final_tooltip,
                icon_revision: 0,
                source: TrayEntrySource::Registry,
            });
        }
    }

    out.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    out
}
