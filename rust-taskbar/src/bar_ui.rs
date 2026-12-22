use crate::appbar::{
    ensure_native_taskbars_hidden, ensure_native_taskbars_restored, enumerate_monitors,
    hide_native_taskbars, is_foreground_fullscreen_on_monitor,
    AppBarRegistration, MonitorRect, NativeTaskbarGuard,
};
use crate::d2d::{Align, D2dRenderer, FontKind};
use crate::flyouts::{
    alt_tab_cancel, alt_tab_commit, alt_tab_nav, alt_tab_step, create_flyout_window,
    create_osd_window, draw_vector_battery, hide_flyout, is_any_flyout_visible,
    is_flyout_visible_kind, notification_badge_status, notify_flyout_icon_ready,
    on_flyout_notifs_updated, on_flyout_sys_updated, on_flyout_tray_updated,
    refresh_flyout_windows, show_volume_osd, tick_background_focus_timer, toggle_flyout,
    update_flyout_theme, FlyoutKind, CMD_OPEN_CONFIG, CMD_PEEK_NATIVE_TRAY, CMD_REFRESH_WINDOWS,
    CMD_RELOAD_PINS, CMD_RESTORE_AND_EXIT, CMD_THEME_CHANGED, CMD_TOGGLE_ALIGNMENT,
    CMD_TRAY_PREFS_CHANGED, WM_APP_FLYOUT_COMMAND,
};
use crate::shell_guardian;
use crate::sys_info;
use crate::sys_worker::{
    SysCmd, SysWorkerHandle, WM_APP_NOTIFS_UPDATED, WM_APP_SYNC_BAR_STATUS, WM_APP_SYS_UPDATED,
    WM_APP_TRAY_UPDATED,
};
use crate::touchpad_win::restore_native_three_finger_setting;
use crate::tray::{TrayClickKind, TrayClickOutcome, TrayManager};
use crate::win_util::{
    apply_acrylic_backdrop, apply_pill_window_region, enable_dark_win32_menus,
    inject_dummy_mask_key, launch_app, load_embedded_app_icon, module_handle, read_lnk_aumid,
    read_system_theme_and_accent, resolve_lnk_target, shell_open, to_wide,
    toggle_quicksearch_start, trim_working_set, AsyncIconStore, WINLITE_INJECT_TAG,
};
use crate::window_tracker::{
    activate_or_toggle_window, clear_dirty_flag, clear_fullscreen_flag, clear_native_tray_flag,
    close_window, enumerate_taskbar_windows, toggle_show_desktop, WinEventWatcher,
};
use std::cell::Cell;
use parking_lot::Mutex;
use rust_taskbar::config::{
    canonical_app_key_with_args, deduplicate_pins, discover_default_pins_from_dir, load_pinned,
    load_tray_prefs, parse_relaunch_command, save_pinned, save_tray_prefs,
    windows_user_pinned_dir, AppAlignment, Config, PinnedApp, TaskbarPosition, TrayMode, TrayPrefs,
};
use rust_taskbar::layout::{
    compute_docked_rects, compute_drag_visual_offsets, compute_pin_drop_index, BarHitTarget,
    BarLayout, LayoutOptions, RectF, RectI,
};
use rust_taskbar::model::{
    effective_media_status, format_clock_time, format_media_tooltip, format_short_date,
    merge_pins_and_windows, volume_glyph, wifi_glyph, AudioStatus, BatteryStatus,
    KeyboardLayoutInfo, MediaStatus, NotificationSource, RadioStatus, TaskbarItem, TrayAppEntry,
    WifiStatus, WindowEntry,
};
use rust_taskbar::theme::{
    load_shared_theme_preset, Rgba, TaskbarPalette, ThemeMode, DEFAULT_ACCENT_RGB,
    WINLITE_CONFIG_BROADCAST_MSG, WINLITE_THEME_BROADCAST_MSG,
};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use win_lite_core::popup_menu::{show_popup_menu, MenuAlign, MenuItem};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, MonitorFromRect, ScreenToClient, UpdateWindow,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_LMENU, VK_LWIN, VK_MENU, VK_RIGHT, VK_RMENU,
    VK_RWIN, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetWindowRect, IsWindowVisible, KillTimer, LoadCursorW,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetTimer, SetWindowPos,
    SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx, CS_DBLCLKS, CS_HREDRAW,
    CS_VREDRAW, HHOOK, HWND_BOTTOM, HWND_TOPMOST, IDC_ARROW, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN,
    LLKHF_INJECTED, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
    SW_SHOWNOACTIVATE, WH_KEYBOARD_LL, WM_APP, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_DWMCOLORIZATIONCOLORCHANGED, WM_ENDSESSION, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_SIZE, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_THEMECHANGED: u32 = 0x031A;
const WM_POWERBROADCAST: u32 = 0x0218;
const PBT_APMRESUMESUSPEND: usize = 0x0007;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
const WM_APP_ICON_READY: u32 = WM_APP + 10;
const WM_APP_WINDOWS_DIRTY: u32 = WM_APP + 11;
const WM_APP_APPBAR_CB: u32 = WM_APP + 12;
const WM_APP_NATIVE_TRAY_SHOWN: u32 = WM_APP + 13;
const WM_APP_FULLSCREEN_CHECK: u32 = WM_APP + 14;
const WM_APP_TOGGLE_TASKVIEW: u32 = WM_APP + 15;
const WM_APP_ALTTAB_STEP: u32 = WM_APP + 17;
const WM_APP_ALTTAB_NAV: u32 = WM_APP + 18;
const WM_APP_ALTTAB_COMMIT: u32 = WM_APP + 19;
const WM_APP_ALTTAB_CANCEL: u32 = WM_APP + 20;

thread_local! {
    static DOCKING_PRIMARY: Cell<bool> = const { Cell::new(false) };
}

struct DockGuard;

impl DockGuard {
    fn enter() -> Option<Self> {
        DOCKING_PRIMARY.with(|c| {
            if c.get() {
                None
            } else {
                c.set(true);
                Some(Self)
            }
        })
    }
}

impl Drop for DockGuard {
    fn drop(&mut self) {
        DOCKING_PRIMARY.with(|c| c.set(false));
    }
}

fn expected_bar_rect_for_monitor(mon: RECT, pos: TaskbarPosition, bar_h_px: i32) -> RECT {
    let (bar_i, _) = compute_docked_rects(
        RectI::new(mon.left, mon.top, mon.right, mon.bottom),
        pos,
        bar_h_px,
    );
    RECT {
        left: bar_i.left,
        top: bar_i.top,
        right: bar_i.right,
        bottom: bar_i.bottom,
    }
}

#[inline]
fn rects_equal(a: RECT, b: RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

static TB_BAR_HWND_RAW: AtomicIsize = AtomicIsize::new(0);
static TB_KB_HOOK_RAW: AtomicIsize = AtomicIsize::new(0);
static TB_REPLACE_TASK_VIEW: AtomicBool = AtomicBool::new(true);
static TB_REPLACE_ALT_TAB: AtomicBool = AtomicBool::new(true);
static TB_LWIN_DOWN: AtomicBool = AtomicBool::new(false);
static TB_RWIN_DOWN: AtomicBool = AtomicBool::new(false);
static TB_LALT_DOWN: AtomicBool = AtomicBool::new(false);
static TB_RALT_DOWN: AtomicBool = AtomicBool::new(false);
static TB_WINTAB_SWALLOWED: AtomicBool = AtomicBool::new(false);
static TB_ALTTAB_ACTIVE: AtomicBool = AtomicBool::new(false);
static TB_ALTTAB_SWALLOWED: AtomicBool = AtomicBool::new(false);

fn reset_taskview_key_state() {
    TB_LWIN_DOWN.store(false, Ordering::Release);
    TB_RWIN_DOWN.store(false, Ordering::Release);
    TB_LALT_DOWN.store(false, Ordering::Release);
    TB_RALT_DOWN.store(false, Ordering::Release);
    TB_WINTAB_SWALLOWED.store(false, Ordering::Release);
    TB_ALTTAB_ACTIVE.store(false, Ordering::Release);
    TB_ALTTAB_SWALLOWED.store(false, Ordering::Release);
}

fn install_taskview_kb_hook() {
    if TB_KB_HOOK_RAW.load(Ordering::Acquire) != 0 {
        return;
    }
    unsafe {
        let hinst = module_handle();
        if let Ok(hhook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(taskbar_ll_keyboard_proc), hinst, 0)
        {
            let raw = hhook.0 as isize;
            if raw != 0
                && TB_KB_HOOK_RAW
                    .compare_exchange(0, raw, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
            {
                let _ = UnhookWindowsHookEx(hhook);
            }
        }
    }
}

fn uninstall_taskview_kb_hook() {
    let raw = TB_KB_HOOK_RAW.swap(0, Ordering::AcqRel);
    reset_taskview_key_state();
    if raw != 0 {
        unsafe {
            let _ = UnhookWindowsHookEx(HHOOK(raw as *mut _));
        }
    }
}

fn sync_taskview_interception(replace_tv: bool, replace_at: bool) {
    TB_REPLACE_TASK_VIEW.store(replace_tv, Ordering::Release);
    TB_REPLACE_ALT_TAB.store(replace_at, Ordering::Release);
    if replace_tv || replace_at {
        install_taskview_kb_hook();
    } else {
        uninstall_taskview_kb_hook();
    }
}

unsafe extern "system" fn taskbar_ll_keyboard_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if kb.dwExtraInfo != WINLITE_INJECT_TAG {
            let msg = wparam.0 as u32;
            let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
            let bar_raw = TB_BAR_HWND_RAW.load(Ordering::Acquire);

            if kb.vkCode == VK_LWIN.0 as u32 {
                if is_down || is_up {
                    TB_LWIN_DOWN.store(is_down, Ordering::Release);
                }
            } else if kb.vkCode == VK_RWIN.0 as u32 {
                if is_down || is_up {
                    TB_RWIN_DOWN.store(is_down, Ordering::Release);
                }
            } else if kb.vkCode == VK_LMENU.0 as u32 || kb.vkCode == VK_RMENU.0 as u32 {
                if kb.vkCode == VK_LMENU.0 as u32 {
                    if is_down || is_up {
                        TB_LALT_DOWN.store(is_down, Ordering::Release);
                    }
                } else if is_down || is_up {
                    TB_RALT_DOWN.store(is_down, Ordering::Release);
                }
                if is_up
                    && TB_ALTTAB_ACTIVE.load(Ordering::Acquire)
                    && !TB_LALT_DOWN.load(Ordering::Acquire)
                    && !TB_RALT_DOWN.load(Ordering::Acquire)
                {
                    TB_ALTTAB_ACTIVE.store(false, Ordering::Release);
                    if bar_raw != 0 {
                        let _ = PostMessageW(
                            HWND(bar_raw as *mut _),
                            WM_APP_ALTTAB_COMMIT,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            } else if TB_ALTTAB_ACTIVE.load(Ordering::Acquire) {
                let lalt_async = (GetAsyncKeyState(VK_LMENU.0 as i32) as u16 & 0x8000) != 0;
                let ralt_async = (GetAsyncKeyState(VK_RMENU.0 as i32) as u16 & 0x8000) != 0;
                if !lalt_async && !ralt_async {
                    TB_LALT_DOWN.store(false, Ordering::Release);
                    TB_RALT_DOWN.store(false, Ordering::Release);
                    TB_ALTTAB_ACTIVE.store(false, Ordering::Release);
                    if bar_raw != 0 {
                        let _ = PostMessageW(
                            HWND(bar_raw as *mut _),
                            WM_APP_ALTTAB_COMMIT,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                } else if is_down && kb.vkCode == VK_ESCAPE.0 as u32 {
                    TB_ALTTAB_ACTIVE.store(false, Ordering::Release);
                    if bar_raw != 0 {
                        let _ = PostMessageW(
                            HWND(bar_raw as *mut _),
                            WM_APP_ALTTAB_CANCEL,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                    return LRESULT(1);
                } else if is_down {
                    let nav_dir = if kb.vkCode == VK_LEFT.0 as u32 {
                        Some(1usize)
                    } else if kb.vkCode == VK_RIGHT.0 as u32 {
                        Some(2usize)
                    } else if kb.vkCode == VK_UP.0 as u32 {
                        Some(3usize)
                    } else if kb.vkCode == VK_DOWN.0 as u32 {
                        Some(4usize)
                    } else {
                        None
                    };
                    if let Some(dir) = nav_dir {
                        if bar_raw != 0 {
                            let _ = PostMessageW(
                                HWND(bar_raw as *mut _),
                                WM_APP_ALTTAB_NAV,
                                WPARAM(dir),
                                LPARAM(0),
                            );
                        }
                        return LRESULT(1);
                    }
                }
            }

            if kb.vkCode == VK_TAB.0 as u32 {
                if is_down {
                    let injected = (kb.flags.0 & LLKHF_INJECTED.0) != 0;
                    let lwin_async = (GetAsyncKeyState(VK_LWIN.0 as i32) as u16 & 0x8000) != 0;
                    let rwin_async = (GetAsyncKeyState(VK_RWIN.0 as i32) as u16 & 0x8000) != 0;
                    let ctrl_held = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                    let alt_held = (kb.flags.0 & LLKHF_ALTDOWN.0) != 0
                        || (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0
                        || (GetAsyncKeyState(VK_LMENU.0 as i32) as u16 & 0x8000) != 0
                        || (GetAsyncKeyState(VK_RMENU.0 as i32) as u16 & 0x8000) != 0;

                    if !injected && !lwin_async && !rwin_async {
                        // Self-heal stale Win-down flags if a key-up was missed during UAC/lock.
                        TB_LWIN_DOWN.store(false, Ordering::Release);
                        TB_RWIN_DOWN.store(false, Ordering::Release);
                    }
                    let win_held = if injected {
                        TB_LWIN_DOWN.load(Ordering::Acquire)
                            || TB_RWIN_DOWN.load(Ordering::Acquire)
                            || lwin_async
                            || rwin_async
                    } else {
                        lwin_async || rwin_async
                    };

                    if TB_REPLACE_TASK_VIEW.load(Ordering::Relaxed)
                        && win_held
                        && !ctrl_held
                        && !alt_held
                    {
                        TB_WINTAB_SWALLOWED.store(true, Ordering::SeqCst);
                        inject_dummy_mask_key();
                        if bar_raw != 0 {
                            let _ = PostMessageW(
                                HWND(bar_raw as *mut _),
                                WM_APP_TOGGLE_TASKVIEW,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        return LRESULT(1);
                    }

                    if TB_REPLACE_ALT_TAB.load(Ordering::Relaxed)
                        && alt_held
                        && !ctrl_held
                        && !win_held
                    {
                        let shift_held = (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                        TB_ALTTAB_ACTIVE.store(true, Ordering::SeqCst);
                        TB_ALTTAB_SWALLOWED.store(true, Ordering::SeqCst);
                        if bar_raw != 0 {
                            let _ = PostMessageW(
                                HWND(bar_raw as *mut _),
                                WM_APP_ALTTAB_STEP,
                                WPARAM(if shift_held { 1 } else { 0 }),
                                LPARAM(0),
                            );
                        }
                        return LRESULT(1);
                    }
                } else if is_up {
                    if TB_WINTAB_SWALLOWED.swap(false, Ordering::SeqCst) {
                        return LRESULT(1);
                    }
                    if TB_ALTTAB_SWALLOWED.swap(false, Ordering::SeqCst) {
                        return LRESULT(1);
                    }
                }
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

const TIMER_CLOCK_STATUS: usize = 101;
const TIMER_GUARDIAN: usize = 102;
const TIMER_FULLSCREEN_CHECK: usize = 103;
const TIMER_TOOLTIP: usize = 105;

const TOOLTIP_DELAY_MS: u32 = 350;
const NATIVE_PEEK_SUPPRESS_MS: u64 = 1200;
const MAX_D2D_RECREATE_RETRIES: u8 = 3;

const IDM_WINX_BASE: usize = 1000;
const IDM_BAR_BASE: usize = 2000;
const IDM_APP_BASE: usize = 3000;
const IDM_TRAY_BASE: usize = 4000;

struct BarState {
    hwnd: HWND,
    own_pid: u32,
    cfg: Config,
    palette: TaskbarPalette,
    scale: f32,
    monitor_rect: RECT,
    bar_rect: RECT,
    pins: Vec<PinnedApp>,
    windows: Vec<WindowEntry>,
    items: Vec<TaskbarItem>,
    flashing_hwnds: HashSet<isize>,
    tray_prefs: TrayPrefs,
    promoted_tray: Vec<TrayAppEntry>,
    layout: BarLayout,
    hover: Option<BarHitTarget>,
    tracking_mouse: bool,
    drag_pin_idx: Option<usize>,
    drag_start_x: f32,
    drag_cursor_x: f32,
    drag_moved: bool,
    drag_preview_idx: Option<usize>,
    lbuttondown_fg_hwnd: isize,
    show_desktop_active: bool,
    fullscreen_lowered: bool,
    deferred_redock: bool,
    native_peek_until: Option<Instant>,
    last_taskview_hotkey_at: Option<Instant>,
    last_clock_text: String,
    last_date_text: String,
    last_notif_badge: (usize, bool),
    tooltip_pending: Option<(BarHitTarget, String, i32)>,
    recreate_retries: u8,
    wifi: WifiStatus,
    audio: AudioStatus,
    battery: BatteryStatus,
    keyboard: KeyboardLayoutInfo,
    media: MediaStatus,
    radio: RadioStatus,
    renderer: Option<D2dRenderer>,
    icons: Option<Arc<AsyncIconStore>>,
    worker: Option<Arc<SysWorkerHandle>>,
    tray: Option<Arc<TrayManager>>,
    appbar: Option<AppBarRegistration>,
    taskbar_created_msg: u32,
    shellhook_msg: u32,
    winlite_theme_msg: u32,
    winlite_config_msg: u32,
}

unsafe impl Send for BarState {}

struct TooltipState {
    hwnd: HWND,
    visible: bool,
    text: String,
    palette: TaskbarPalette,
    scale: f32,
    recreate_retries: u8,
    renderer: Option<D2dRenderer>,
}

unsafe impl Send for TooltipState {}

struct SecondaryBarState {
    hwnd: HWND,
    hmonitor: isize,
    monitor_rect: RECT,
    bar_rect: RECT,
    scale: f32,
    items: Vec<TaskbarItem>,
    layout: BarLayout,
    hover: Option<BarHitTarget>,
    tracking_mouse: bool,
    fullscreen_lowered: bool,
    recreate_retries: u8,
    renderer: Option<D2dRenderer>,
}

unsafe impl Send for SecondaryBarState {}

static BAR_STATE: OnceLock<Mutex<BarState>> = OnceLock::new();
static TOOLTIP_STATE: OnceLock<Mutex<TooltipState>> = OnceLock::new();
static SECONDARY_BARS: OnceLock<Mutex<Vec<SecondaryBarState>>> = OnceLock::new();

fn bar_lock() -> &'static Mutex<BarState> {
    BAR_STATE.get_or_init(|| {
        let palette = TaskbarPalette::for_mode(ThemeMode::Dark, DEFAULT_ACCENT_RGB);
        Mutex::new(BarState {
            hwnd: HWND::default(),
            own_pid: unsafe { GetCurrentProcessId() },
            cfg: Config::default(),
            palette,
            scale: 1.0,
            monitor_rect: RECT::default(),
            bar_rect: RECT::default(),
            pins: Vec::new(),
            windows: Vec::new(),
            items: Vec::new(),
            flashing_hwnds: HashSet::new(),
            tray_prefs: TrayPrefs::default(),
            promoted_tray: Vec::new(),
            layout: BarLayout::compute(
                1920.0,
                48.0,
                1.0,
                0,
                LayoutOptions {
                    alignment: AppAlignment::Center,
                    show_task_view: true,
                    show_tray_chevron: true,
                    show_keyboard_layout: true,
                    show_clock_seconds: false,
                    has_battery: true,
                    promoted_tray_count: 0,
                    show_media_player: false,
                    media_compact: false,
                },
            ),
            hover: None,
            tracking_mouse: false,
            drag_pin_idx: None,
            drag_start_x: 0.0,
            drag_cursor_x: 0.0,
            drag_moved: false,
            drag_preview_idx: None,
            lbuttondown_fg_hwnd: 0,
            show_desktop_active: false,
            fullscreen_lowered: false,
            deferred_redock: false,
            native_peek_until: None,
            last_taskview_hotkey_at: None,
            last_clock_text: String::new(),
            last_date_text: String::new(),
            last_notif_badge: (0, false),
            tooltip_pending: None,
            recreate_retries: 0,
            wifi: WifiStatus::default(),
            audio: AudioStatus::default(),
            battery: BatteryStatus::default(),
            keyboard: KeyboardLayoutInfo::default(),
            media: MediaStatus::default(),
            radio: RadioStatus::default(),
            renderer: None,
            icons: None,
            worker: None,
            tray: None,
            appbar: None,
            taskbar_created_msg: 0,
            shellhook_msg: 0,
            winlite_theme_msg: 0,
            winlite_config_msg: 0,
        })
    })
}

fn tooltip_lock() -> &'static Mutex<TooltipState> {
    TOOLTIP_STATE.get_or_init(|| {
        Mutex::new(TooltipState {
            hwnd: HWND::default(),
            visible: false,
            text: String::new(),
            palette: TaskbarPalette::for_mode(ThemeMode::Dark, DEFAULT_ACCENT_RGB),
            scale: 1.0,
            recreate_retries: 0,
            renderer: None,
        })
    })
}

fn secondary_lock() -> &'static Mutex<Vec<SecondaryBarState>> {
    SECONDARY_BARS.get_or_init(|| Mutex::new(Vec::new()))
}

fn invalidate_hwnd(hwnd: HWND) {
    if !hwnd.0.is_null() {
        unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

fn is_peeking_native_locked(g: &BarState) -> bool {
    g.native_peek_until
        .map(|until| Instant::now() < until)
        .unwrap_or(false)
}

fn current_clock_strings(use_24h: bool, show_seconds: bool) -> (String, String) {
    let lt = unsafe { GetLocalTime() };
    (
        format_clock_time(lt.wHour, lt.wMinute, lt.wSecond, use_24h, show_seconds),
        format_short_date(lt.wYear, lt.wMonth, lt.wDay),
    )
}

fn resolve_pin_targets(pins: &mut [PinnedApp]) -> bool {
    let mut changed = false;
    for pin in pins {
        if pin.target.to_ascii_lowercase().ends_with(".lnk") {
            if let Some((resolved_exe, args, aumid)) = resolve_lnk_target(&pin.target) {
                if pin.icon_path.is_empty() {
                    pin.icon_path = pin.target.clone();
                }
                pin.target = resolved_exe;
                if pin.args.is_empty() {
                    pin.args = args;
                }
                if pin.aumid.is_none() && aumid.is_some() {
                    pin.aumid = aumid;
                }
                let key = canonical_app_key_with_args(&pin.target, &pin.args, pin.aumid.as_deref());
                if !key.is_empty() {
                    pin.id = key;
                }
                changed = true;
            }
        } else if pin.aumid.is_none() && pin.icon_path.to_ascii_lowercase().ends_with(".lnk") {
            if let Some(aumid) = read_lnk_aumid(&pin.icon_path) {
                pin.aumid = Some(aumid);
                let key = canonical_app_key_with_args(&pin.target, &pin.args, pin.aumid.as_deref());
                if !key.is_empty() && key != pin.id {
                    pin.id = key;
                }
                changed = true;
            }
        } else if matches!(
            pin.id.as_str(),
            "chrome_proxy" | "msedge_proxy" | "brave_proxy"
        ) {
            let key = canonical_app_key_with_args(&pin.target, &pin.args, pin.aumid.as_deref());
            if !key.is_empty() && key != pin.id {
                pin.id = key;
                changed = true;
            }
        }
    }
    changed
}

fn compute_effective_promoted_tray(
    tray: Option<&Arc<TrayManager>>,
    cfg: &Config,
    prefs: &TrayPrefs,
) -> Vec<TrayAppEntry> {
    if !cfg.show_promoted_tray_icons || cfg.tray_mode == TrayMode::NativeOverflow {
        return Vec::new();
    }
    match tray {
        Some(tm) => tm.promoted_entries(cfg, prefs),
        None => Vec::new(),
    }
}

fn promoted_tray_count_for_layout(g: &BarState) -> usize {
    if g.cfg.show_promoted_tray_icons && g.cfg.tray_mode != TrayMode::NativeOverflow {
        g.promoted_tray.len()
    } else {
        0
    }
}

fn recompute_items_and_layout(g: &mut BarState) {
    g.items = merge_pins_and_windows(&g.pins, &g.windows);
    let w = (g.bar_rect.right - g.bar_rect.left).max(1) as f32;
    let h = (g.bar_rect.bottom - g.bar_rect.top).max(1) as f32;
    let promoted_count = promoted_tray_count_for_layout(g);
    let (eff_media, _) = effective_media_status(&g.media, &g.radio);
    g.layout = BarLayout::compute(
        w,
        h,
        g.scale,
        g.items.len(),
        LayoutOptions {
            alignment: g.cfg.alignment,
            show_task_view: g.cfg.show_task_view,
            show_tray_chevron: g.cfg.show_tray_chevron,
            show_keyboard_layout: g.cfg.show_keyboard_layout,
            show_clock_seconds: g.cfg.show_clock_seconds,
            has_battery: g.battery.present,
            promoted_tray_count: promoted_count,
            show_media_player: g.cfg.show_media_player,
            media_compact: !eff_media.active,
        },
    );
}

fn collect_tray_icon_screen_rects(g: &BarState) -> Vec<(TrayAppEntry, RECT)> {
    let mut out = Vec::new();
    for (idx, r) in g.layout.tray_icon_rects.iter().enumerate() {
        let Some(entry) = g.promoted_tray.get(idx) else {
            break;
        };
        let left = g.bar_rect.left + r.x.round() as i32;
        let top = g.bar_rect.top + r.y.round() as i32;
        let right = left + r.w.round() as i32;
        let bottom = top + r.h.round() as i32;
        out.push((
            entry.clone(),
            RECT {
                left,
                top,
                right,
                bottom,
            },
        ));
    }
    out
}

fn report_promoted_tray_rects() {
    let (tray_opt, rects) = {
        let g = bar_lock().lock();
        (g.tray.clone(), collect_tray_icon_screen_rects(&g))
    };
    if let Some(tray) = tray_opt {
        for (entry, screen_rc) in rects {
            tray.report_icon_rect(&entry, screen_rc);
        }
    }
}

fn refresh_promoted_tray_and_layout(hwnd: HWND, force_repaint: bool) {
    let (tray_opt, cfg, prefs) = {
        let g = bar_lock().lock();
        (g.tray.clone(), g.cfg.clone(), g.tray_prefs.clone())
    };
    let next_promoted = compute_effective_promoted_tray(tray_opt.as_ref(), &cfg, &prefs);
    let (changed, rects) = {
        let mut g = bar_lock().lock();
        let prev_len = g.promoted_tray.len();
        let diff = g.promoted_tray != next_promoted;
        g.promoted_tray = next_promoted;
        let count_changed = prev_len != g.promoted_tray.len();
        if diff || count_changed {
            recompute_items_and_layout(&mut g);
        }
        (diff || count_changed, collect_tray_icon_screen_rects(&g))
    };
    if let Some(tray) = tray_opt {
        for (entry, screen_rc) in rects {
            tray.report_icon_rect(&entry, screen_rc);
        }
    }
    if changed || force_repaint {
        invalidate_hwnd(hwnd);
    }
}

fn sync_bar_status_from_worker(hwnd: HWND) {
    let worker_opt = bar_lock().lock().worker.clone();
    let Some(worker) = worker_opt else {
        return;
    };
    let (wifi, audio, battery, keyboard, media, radio) = {
        let cache = worker.cache();
        let c = cache.lock();
        (
            c.snapshot.wifi.clone(),
            c.snapshot.audio.clone(),
            c.snapshot.battery.clone(),
            c.snapshot.keyboard.clone(),
            c.snapshot.media.clone(),
            c.snapshot.radio.clone(),
        )
    };
    let (changed, tray_opt, rects) = {
        let mut g = bar_lock().lock();
        let bat_present_changed = g.battery.present != battery.present;
        let prev_eff_active = effective_media_status(&g.media, &g.radio).0.active;
        let next_eff_active = effective_media_status(&media, &radio).0.active;
        let media_active_changed = prev_eff_active != next_eff_active;
        let diff = g.wifi != wifi
            || g.audio != audio
            || g.battery != battery
            || g.keyboard != keyboard
            || g.media != media
            || g.radio != radio;
        if diff {
            g.wifi = wifi;
            g.audio = audio;
            g.battery = battery;
            g.keyboard = keyboard;
            g.media = media;
            g.radio = radio;
        }
        let rects = if bat_present_changed || media_active_changed {
            recompute_items_and_layout(&mut g);
            collect_tray_icon_screen_rects(&g)
        } else {
            Vec::new()
        };
        (diff, g.tray.clone(), rects)
    };
    if !rects.is_empty() {
        if let Some(tray) = tray_opt {
            for (entry, screen_rc) in rects {
                tray.report_icon_rect(&entry, screen_rc);
            }
        }
    }
    if changed {
        invalidate_hwnd(hwnd);
    }
}

fn refresh_windows_and_repaint(hwnd: HWND) {
    let (own_pid, flashing) = {
        let g = bar_lock().lock();
        (g.own_pid, g.flashing_hwnds.clone())
    };
    let windows = enumerate_taskbar_windows(own_pid, &flashing);
    let (items_copy, pins_copy, cfg_copy, tray_opt, rects) = {
        let mut g = bar_lock().lock();
        let active_hwnds: HashSet<isize> = windows.iter().map(|w| w.hwnd).collect();
        g.flashing_hwnds.retain(|h| active_hwnds.contains(h));
        g.windows = windows;
        recompute_items_and_layout(&mut g);
        (
            g.items.clone(),
            g.pins.clone(),
            g.cfg.clone(),
            g.tray.clone(),
            collect_tray_icon_screen_rects(&g),
        )
    };
    if let Some(tray) = tray_opt {
        for (entry, screen_rc) in rects {
            tray.report_icon_rect(&entry, screen_rc);
        }
    }
    update_secondary_bars_windows(&pins_copy, &items_copy, &cfg_copy);
    refresh_flyout_windows(items_copy);
    invalidate_hwnd(hwnd);
}

fn update_secondary_bars_windows(pins: &[PinnedApp], all_items: &[TaskbarItem], cfg: &Config) {
    let all_windows: Vec<WindowEntry> = all_items
        .iter()
        .flat_map(|it| it.windows.iter().cloned())
        .collect();
    let mut to_invalidate = Vec::new();
    {
        let mut bars = secondary_lock().lock();
        for bar in bars.iter_mut() {
            let mon_wins: Vec<WindowEntry> = all_windows
                .iter()
                .filter(|w| w.monitor_id == bar.hmonitor)
                .cloned()
                .collect();
            let merged = merge_pins_and_windows(pins, &mon_wins);
            let w = (bar.bar_rect.right - bar.bar_rect.left).max(1) as f32;
            let h = (bar.bar_rect.bottom - bar.bar_rect.top).max(1) as f32;
            bar.items = merged;
            bar.layout = BarLayout::compute(
                w,
                h,
                bar.scale,
                bar.items.len(),
                LayoutOptions {
                    alignment: cfg.alignment,
                    show_task_view: false,
                    show_tray_chevron: false,
                    show_keyboard_layout: false,
                    show_clock_seconds: cfg.show_clock_seconds,
                    has_battery: false,
                    promoted_tray_count: 0,
                    show_media_player: false,
                    media_compact: false,
                },
            );
            to_invalidate.push(bar.hwnd);
        }
    }
    for h in to_invalidate {
        invalidate_hwnd(h);
    }
}

fn invalidate_all_secondary_bars() {
    let hwnds: Vec<HWND> = secondary_lock().lock().iter().map(|b| b.hwnd).collect();
    for h in hwnds {
        invalidate_hwnd(h);
    }
}

fn check_fullscreen_state(hwnd: HWND) {
    let (auto_hide, hide_native, mon_rc, own_pid, was_lowered, peeking, server_mode) = {
        let g = bar_lock().lock();
        let srv = g.tray.as_ref().map(|t| t.is_standalone_server()).unwrap_or(false);
        (
            g.cfg.auto_hide_on_fullscreen,
            g.cfg.hide_native_taskbar,
            g.monitor_rect,
            g.own_pid,
            g.fullscreen_lowered,
            is_peeking_native_locked(&g),
            srv,
        )
    };
    if peeking || crate::tray::is_native_hide_suppressed() {
        return;
    }
    if hide_native && !server_mode {
        ensure_native_taskbars_hidden();
    }
    if auto_hide && mon_rc.right > mon_rc.left && mon_rc.bottom > mon_rc.top {
        let is_fs = is_foreground_fullscreen_on_monitor(mon_rc, own_pid);
        if is_fs != was_lowered {
            let (need_deferred_redock, worker_opt) = {
                let mut g = bar_lock().lock();
                g.fullscreen_lowered = is_fs;
                let dr = g.deferred_redock;
                if !is_fs {
                    g.deferred_redock = false;
                }
                (dr, g.worker.clone())
            };
            if is_fs {
                cancel_and_hide_tooltip(hwnd);
                hide_flyout();
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_BOTTOM,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            } else {
                let (expected_rc, visible_mismatch) = {
                    let g = bar_lock().lock();
                    let mut actual = RECT::default();
                    let got = unsafe { GetWindowRect(hwnd, &mut actual).is_ok() };
                    let mismatch = !got
                        || g.bar_rect.bottom <= g.bar_rect.top
                        || !rects_equal(actual, g.bar_rect);
                    (g.bar_rect, mismatch)
                };
                if need_deferred_redock || visible_mismatch || expected_rc.bottom <= expected_rc.top {
                    dock_bar_to_primary_monitor(hwnd);
                    sync_secondary_bars();
                } else {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            expected_rc.left,
                            expected_rc.top,
                            (expected_rc.right - expected_rc.left).max(1),
                            (expected_rc.bottom - expected_rc.top).max(1),
                            SWP_NOACTIVATE,
                        );
                    }
                    invalidate_hwnd(hwnd);
                }
                if let Some(worker) = worker_opt {
                    worker.send(SysCmd::RefreshBarStatus);
                    worker.send(SysCmd::RefreshNotifications);
                }
            }
        }
    }

    if auto_hide {
        let sec_checks: Vec<(HWND, RECT, bool)> = secondary_lock()
            .lock()
            .iter()
            .map(|b| (b.hwnd, b.monitor_rect, b.fullscreen_lowered))
            .collect();
        let mut updates = Vec::new();
        for (shwnd, smon, swas) in sec_checks {
            if smon.right > smon.left && smon.bottom > smon.top {
                let is_fs = is_foreground_fullscreen_on_monitor(smon, own_pid);
                if is_fs != swas {
                    updates.push((shwnd, is_fs));
                }
            }
        }
        if !updates.is_empty() {
            {
                let mut bars = secondary_lock().lock();
                for (shwnd, is_fs) in &updates {
                    if let Some(b) = bars.iter_mut().find(|b| b.hwnd.0 == shwnd.0) {
                        b.fullscreen_lowered = *is_fs;
                    }
                }
            }
            for (shwnd, is_fs) in updates {
                unsafe {
                    if is_fs {
                        let _ = ShowWindow(shwnd, SW_HIDE);
                        let _ = SetWindowPos(
                            shwnd,
                            HWND_BOTTOM,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    } else {
                        let _ = ShowWindow(shwnd, SW_SHOWNOACTIVATE);
                        let _ = SetWindowPos(
                            shwnd,
                            HWND_TOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                        invalidate_hwnd(shwnd);
                    }
                }
            }
        }
    }
}

fn dock_bar_to_primary_monitor(hwnd: HWND) {
    let Some(_guard) = DockGuard::enter() else {
        return;
    };
    let monitors = enumerate_monitors();
    let primary = monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
        .copied();
    let Some(mon) = primary else {
        return;
    };

    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };

    let (auto_hide, own_pid, pos, height_dip) = {
        let g = bar_lock().lock();
        (
            g.cfg.auto_hide_on_fullscreen,
            g.own_pid,
            g.cfg.position,
            g.cfg.height_px,
        )
    };
    let bar_h_px = (height_dip as f32 * scale).round() as i32;
    let expected_rc = expected_bar_rect_for_monitor(mon.rc_monitor, pos, bar_h_px);

    if auto_hide && is_foreground_fullscreen_on_monitor(mon.rc_monitor, own_pid) {
        {
            let mut g = bar_lock().lock();
            g.scale = scale;
            g.monitor_rect = mon.rc_monitor;
            g.bar_rect = expected_rc;
            g.fullscreen_lowered = true;
            g.deferred_redock = true;
        }
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = SetWindowPos(
                hwnd,
                HWND_BOTTOM,
                expected_rc.left,
                expected_rc.top,
                (expected_rc.right - expected_rc.left).max(1),
                (expected_rc.bottom - expected_rc.top).max(1),
                SWP_NOACTIVATE,
            );
        }
        return;
    }

    let (hide_native, mut appbar, mut renderer) = {
        let mut g = bar_lock().lock();
        g.scale = scale;
        g.deferred_redock = false;
        g.fullscreen_lowered = false;
        (
            g.cfg.hide_native_taskbar,
            g.appbar.take(),
            g.renderer.take(),
        )
    };
    let docked_rc = if let Some(ab) = appbar.as_mut() {
        ab.dock_on_monitor(hide_native, mon, pos, bar_h_px, WM_APP_APPBAR_CB)
    } else {
        expected_rc
    };

    let w = (docked_rc.right - docked_rc.left).max(1);
    let h = (docked_rc.bottom - docked_rc.top).max(1);
    if let Some(r) = renderer.as_mut() {
        let _ = r.resize(w as u32, h as u32);
    }

    let (tray_opt, rects) = {
        let mut g = bar_lock().lock();
        g.appbar = appbar;
        g.renderer = renderer;
        g.monitor_rect = mon.rc_monitor;
        g.bar_rect = docked_rc;
        g.recreate_retries = 0;
        recompute_items_and_layout(&mut g);
        (g.tray.clone(), collect_tray_icon_screen_rects(&g))
    };

    if let Some(tray) = tray_opt {
        for (entry, screen_rc) in rects {
            tray.report_icon_rect(&entry, screen_rc);
        }
    }

    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            docked_rc.left,
            docked_rc.top,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(hwnd, None, false);
        let _ = UpdateWindow(hwnd);
    }
}

fn destroy_secondary_bars() {
    let old: Vec<SecondaryBarState> = {
        let mut bars = secondary_lock().lock();
        std::mem::take(&mut *bars)
    };
    for mut bar in old {
        bar.renderer.take();
        if !bar.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(bar.hwnd);
            }
        }
    }
}

fn register_secondary_bar_class() {
    static REGISTERED: OnceLock<()> = OnceLock::new();
    REGISTERED.get_or_init(|| {
        let class_w = to_wide("RustTaskbarSecondaryClass");
        unsafe {
            let hinst = module_handle();
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(secondary_bar_wnd_proc),
                hInstance: hinst.into(),
                hIcon: load_embedded_app_icon(32),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(class_w.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
        }
    });
}

fn sync_secondary_bars() {
    destroy_secondary_bars();

    let (cfg, pal, pins, windows, mut appbar) = {
        let mut g = bar_lock().lock();
        (
            g.cfg.clone(),
            g.palette,
            g.pins.clone(),
            g.windows.clone(),
            g.appbar.take(),
        )
    };

    if !cfg.multi_monitor {
        bar_lock().lock().appbar = appbar;
        return;
    }

    let monitors: Vec<MonitorRect> = enumerate_monitors()
        .into_iter()
        .filter(|m| !m.is_primary)
        .collect();
    if monitors.is_empty() {
        bar_lock().lock().appbar = appbar;
        return;
    }

    register_secondary_bar_class();
    let class_w = to_wide("RustTaskbarSecondaryClass");
    let title_w = to_wide("RustTaskbarSecondary");
    let mut created = Vec::with_capacity(monitors.len());

    for mon in monitors {
        let hmon = unsafe { MonitorFromRect(&mon.rc_monitor, MONITOR_DEFAULTTONEAREST) };
        let sec_hwnd = unsafe {
            let hinst = module_handle();
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(class_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_POPUP,
                mon.rc_monitor.left,
                mon.rc_monitor.top,
                (mon.rc_monitor.right - mon.rc_monitor.left).max(1),
                cfg.height_px.max(24),
                None,
                None,
                hinst,
                None,
            )
            .unwrap_or_default()
        };
        if sec_hwnd.0.is_null() {
            continue;
        }

        let dpi = unsafe { GetDpiForWindow(sec_hwnd) };
        let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
        let bar_h_px = (cfg.height_px as f32 * scale).round() as i32;
        let bar_rc = if let Some(ab) = appbar.as_mut() {
            ab.reserve_secondary_monitor_workarea(mon, cfg.position, bar_h_px)
        } else {
            RECT {
                left: mon.rc_monitor.left,
                top: match cfg.position {
                    TaskbarPosition::Bottom => mon.rc_monitor.bottom - bar_h_px,
                    TaskbarPosition::Top => mon.rc_monitor.top,
                },
                right: mon.rc_monitor.right,
                bottom: match cfg.position {
                    TaskbarPosition::Bottom => mon.rc_monitor.bottom,
                    TaskbarPosition::Top => mon.rc_monitor.top + bar_h_px,
                },
            }
        };

        let w = (bar_rc.right - bar_rc.left).max(1);
        let h = (bar_rc.bottom - bar_rc.top).max(1);
        apply_acrylic_backdrop(
            sec_hwnd,
            pal.mode,
            pal.backdrop,
            false,
            pal.dwm_border_colorref,
        );
        let mut renderer = D2dRenderer::new(sec_hwnd).ok();
        if let Some(r) = renderer.as_mut() {
            let _ = r.resize(w as u32, h as u32);
        }

        let hmon_raw = hmon.0 as isize;
        let mon_wins: Vec<WindowEntry> = windows
            .iter()
            .filter(|win| win.monitor_id == hmon_raw)
            .cloned()
            .collect();
        let items = merge_pins_and_windows(&pins, &mon_wins);
        let layout = BarLayout::compute(
            w as f32,
            h as f32,
            scale,
            items.len(),
            LayoutOptions {
                alignment: cfg.alignment,
                show_task_view: false,
                show_tray_chevron: false,
                show_keyboard_layout: false,
                show_clock_seconds: cfg.show_clock_seconds,
                has_battery: false,
                promoted_tray_count: 0,
                show_media_player: false,
                media_compact: false,
            },
        );

        let own_pid = bar_lock().lock().own_pid;
        let sec_fs =
            cfg.auto_hide_on_fullscreen && is_foreground_fullscreen_on_monitor(mon.rc_monitor, own_pid);
        unsafe {
            if sec_fs {
                let _ = ShowWindow(sec_hwnd, SW_HIDE);
                let _ = SetWindowPos(
                    sec_hwnd,
                    HWND_BOTTOM,
                    bar_rc.left,
                    bar_rc.top,
                    w,
                    h,
                    SWP_NOACTIVATE,
                );
            } else {
                let _ = SetWindowPos(
                    sec_hwnd,
                    HWND_TOPMOST,
                    bar_rc.left,
                    bar_rc.top,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(sec_hwnd, SW_SHOWNOACTIVATE);
                let _ = InvalidateRect(sec_hwnd, None, false);
            }
        }

        created.push(SecondaryBarState {
            hwnd: sec_hwnd,
            hmonitor: hmon_raw,
            monitor_rect: mon.rc_monitor,
            bar_rect: bar_rc,
            scale,
            items,
            layout,
            hover: None,
            tracking_mouse: false,
            fullscreen_lowered: sec_fs,
            recreate_retries: 0,
            renderer,
        });
    }

    bar_lock().lock().appbar = appbar;
    *secondary_lock().lock() = created;
}

fn create_tooltip_window(palette: TaskbarPalette) -> HWND {
    let class_w = to_wide("RustTaskbarTooltipClass");
    let title_w = to_wide("RustTaskbarTooltip");
    let hwnd = unsafe {
        let hinst = module_handle();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(tooltip_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            0,
            0,
            120,
            28,
            None,
            None,
            hinst,
            None,
        )
        .unwrap_or_default()
    };
    if !hwnd.0.is_null() {
        apply_acrylic_backdrop(
            hwnd,
            palette.mode,
            palette.backdrop,
            true,
            palette.dwm_border_colorref,
        );
        let renderer = D2dRenderer::new(hwnd).ok();
        let mut t = tooltip_lock().lock();
        t.hwnd = hwnd;
        t.palette = palette;
        t.renderer = renderer;
    }
    hwnd
}

fn destroy_tooltip_window() {
    let hwnd = {
        let mut t = tooltip_lock().lock();
        t.renderer.take();
        t.visible = false;
        let h = t.hwnd;
        t.hwnd = HWND::default();
        h
    };
    if !hwnd.0.is_null() {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

fn cancel_and_hide_tooltip(bar_hwnd: HWND) {
    let had_pending = {
        let mut g = bar_lock().lock();
        g.tooltip_pending.take().is_some()
    };
    if had_pending && !bar_hwnd.0.is_null() {
        unsafe {
            let _ = KillTimer(bar_hwnd, TIMER_TOOLTIP);
        }
    }
    let tip_hwnd = {
        let mut t = tooltip_lock().lock();
        if t.visible {
            t.visible = false;
            t.hwnd
        } else {
            HWND::default()
        }
    };
    if !tip_hwnd.0.is_null() {
        unsafe {
            let _ = ShowWindow(tip_hwnd, SW_HIDE);
        }
    }
}

fn schedule_tooltip_for_hover(bar_hwnd: HWND, hit: BarHitTarget) {
    let candidate = {
        let g = bar_lock().lock();
        if !g.cfg.show_tooltips || g.drag_pin_idx.is_some() {
            None
        } else {
            match hit {
                BarHitTarget::AppItem(idx) => {
                    match (g.items.get(idx), g.layout.app_rects.get(idx)) {
                        (Some(item), Some(r)) => {
                            let ax = g.bar_rect.left + (r.x + r.w * 0.5).round() as i32;
                            let text = item.name.trim().to_string();
                            if text.is_empty() {
                                None
                            } else {
                                Some((hit, text, ax))
                            }
                        }
                        _ => None,
                    }
                }
                BarHitTarget::TrayIcon(idx) => {
                    match (g.promoted_tray.get(idx), g.layout.tray_icon_rects.get(idx)) {
                        (Some(entry), Some(r)) => {
                            let ax = g.bar_rect.left + (r.x + r.w * 0.5).round() as i32;
                            let tip = if !entry.tooltip.trim().is_empty() {
                                entry.tooltip.trim()
                            } else {
                                entry.name.trim()
                            };
                            if tip.is_empty() {
                                None
                            } else {
                                Some((hit, tip.to_string(), ax))
                            }
                        }
                        _ => None,
                    }
                }
                BarHitTarget::MediaBody => g.layout.media_rect.map(|r| {
                    let ax = g.bar_rect.left + (r.x + r.w * 0.5).round() as i32;
                    let (eff, _) = effective_media_status(&g.media, &g.radio);
                    let txt = if eff.active {
                        format_media_tooltip(&eff)
                    } else {
                        "Media & Lofi Radio".to_string()
                    };
                    (hit, txt, ax)
                }),
                BarHitTarget::MediaPrev => g.layout.media_prev_rect.map(|r| {
                    let ax = g.bar_rect.left + (r.x + r.w * 0.5).round() as i32;
                    (hit, "Previous".to_string(), ax)
                }),
                BarHitTarget::MediaPlayPause => g.layout.media_play_rect.map(|r| {
                    let ax = g.bar_rect.left + (r.x + r.w * 0.5).round() as i32;
                    let (eff, _) = effective_media_status(&g.media, &g.radio);
                    let lbl = if eff.is_playing { "Pause" } else { "Play" };
                    (hit, lbl.to_string(), ax)
                }),
                BarHitTarget::MediaNext => g.layout.media_next_rect.map(|r| {
                    let ax = g.bar_rect.left + (r.x + r.w * 0.5).round() as i32;
                    (hit, "Next".to_string(), ax)
                }),
                _ => None,
            }
        }
    };

    let Some((target, text, ax)) = candidate else {
        cancel_and_hide_tooltip(bar_hwnd);
        return;
    };

    let same_pending = {
        let mut g = bar_lock().lock();
        let same = g
            .tooltip_pending
            .as_ref()
            .map(|(t, txt, _)| *t == target && txt == &text)
            .unwrap_or(false);
        if !same {
            g.tooltip_pending = Some((target, text, ax));
        }
        same
    };

    if !same_pending {
        let tip_hwnd = {
            let mut t = tooltip_lock().lock();
            if t.visible {
                t.visible = false;
                t.hwnd
            } else {
                HWND::default()
            }
        };
        if !tip_hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(tip_hwnd, SW_HIDE);
            }
        }
        unsafe {
            let _ = SetTimer(bar_hwnd, TIMER_TOOLTIP, TOOLTIP_DELAY_MS, None);
        }
    }
}

fn show_pending_tooltip(bar_hwnd: HWND) {
    unsafe {
        let _ = KillTimer(bar_hwnd, TIMER_TOOLTIP);
    }
    let Some(pending) = ({
        let g = bar_lock().lock();
        if !g.cfg.show_tooltips || g.drag_pin_idx.is_some() {
            None
        } else {
            g.tooltip_pending.clone().and_then(|(target, text, anchor_cx)| {
                if g.hover == Some(target) {
                    Some((
                        text,
                        anchor_cx,
                        g.bar_rect,
                        g.monitor_rect,
                        g.cfg.position,
                        g.scale,
                        g.palette,
                    ))
                } else {
                    None
                }
            })
        }
    }) else {
        return;
    };
    let (text, anchor_cx, bar_rc, mon_rc, pos, scale, pal) = pending;
    let display_text = if text.chars().count() > 64 {
        let mut s: String = text.chars().take(63).collect();
        s.push('…');
        s
    } else {
        text
    };

    let (tip_hwnd, mut renderer) = {
        let mut t = tooltip_lock().lock();
        if t.hwnd.0.is_null() {
            return;
        }
        (t.hwnd, t.renderer.take())
    };

    let font_sz = 11.5 * scale;
    let measured = renderer
        .as_ref()
        .map(|r| r.measure_text_width(&display_text, font_sz, FontKind::Regular))
        .unwrap_or_else(|| display_text.chars().count() as f32 * 6.5 * scale);
    let max_w = ((mon_rc.right - mon_rc.left).max(200) as f32 * 0.45).min(360.0 * scale);
    let pill_w = (measured + 20.0 * scale).clamp(40.0 * scale, max_w).round() as i32;
    let pill_h = (28.0 * scale).round() as i32;

    let min_x = mon_rc.left + (6.0 * scale).round() as i32;
    let max_x = (mon_rc.right - pill_w - (6.0 * scale).round() as i32).max(min_x);
    let x = (anchor_cx - pill_w / 2).clamp(min_x, max_x);
    let gap = (8.0 * scale).round() as i32;
    let y = match pos {
        TaskbarPosition::Bottom => bar_rc.top - pill_h - gap,
        TaskbarPosition::Top => bar_rc.bottom + gap,
    };

    if let Some(r) = renderer.as_mut() {
        let _ = r.resize(pill_w.max(1) as u32, pill_h.max(1) as u32);
    }

    {
        let mut t = tooltip_lock().lock();
        t.text = display_text;
        t.palette = pal;
        t.scale = scale;
        t.visible = true;
        t.recreate_retries = 0;
        t.renderer = renderer;
    }

    apply_pill_window_region(tip_hwnd, pill_w, pill_h);
    unsafe {
        let _ = SetWindowPos(
            tip_hwnd,
            HWND_TOPMOST,
            x,
            y,
            pill_w,
            pill_h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = ShowWindow(tip_hwnd, SW_SHOWNOACTIVATE);
        let _ = InvalidateRect(tip_hwnd, None, false);
    }
}

fn paint_tooltip() {
    let (hwnd, mut renderer, text, pal, scale) = {
        let mut t = tooltip_lock().lock();
        let Some(r) = t.renderer.take() else {
            return;
        };
        (t.hwnd, r, t.text.clone(), t.palette, t.scale)
    };

    let mut rc = RECT::default();
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc) };
    let w = (rc.right - rc.left).max(1) as f32;
    let h = (rc.bottom - rc.top).max(1) as f32;

    let mut retry_needed = false;
    if renderer.begin_draw().is_ok() {
        renderer.set_use_squircles(false);
        renderer.clear(Rgba::rgb_u8(0, 0, 0, 0.0));
        let full = RectF::new(0.0, 0.0, w, h);
        let rad = h * 0.5;
        renderer.draw_liquid_glass_panel(
            full,
            rad,
            pal.bar_top,
            pal.bar_bot,
            pal.sheen_top,
            pal.rim_top,
            pal.rim_mid,
            pal.rim_bot,
        );
        renderer.draw_text(
            &text,
            RectF::new(8.0 * scale, 0.0, (w - 16.0 * scale).max(1.0), h),
            11.5 * scale,
            FontKind::Regular,
            Align::Center,
            pal.text,
            false,
        );
        retry_needed = renderer.end_draw().unwrap_or(false);
    }

    if retry_needed {
        renderer.release_target();
    }
    let should_invalidate = {
        let mut t = tooltip_lock().lock();
        if retry_needed {
            t.recreate_retries = t.recreate_retries.saturating_add(1);
            let ok = t.recreate_retries <= MAX_D2D_RECREATE_RETRIES;
            t.renderer = Some(renderer);
            ok
        } else {
            t.recreate_retries = 0;
            t.renderer = Some(renderer);
            false
        }
    };
    if should_invalidate {
        invalidate_hwnd(hwnd);
    }
}

unsafe extern "system" fn tooltip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            let mut renderer = tooltip_lock().lock().renderer.take();
            if let Some(r) = renderer.as_mut() {
                let _ = r.resize(w, h);
            }
            tooltip_lock().lock().renderer = renderer;
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            paint_tooltip();
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn paint_secondary_bar(target_hwnd: HWND) {
    let (mut renderer, icons, pal, layout, items, hover, cfg) = {
        let (pal, icons, cfg) = {
            let g = bar_lock().lock();
            (g.palette, g.icons.clone(), g.cfg.clone())
        };
        let mut bars = secondary_lock().lock();
        let Some(bar) = bars.iter_mut().find(|b| b.hwnd.0 == target_hwnd.0) else {
            return;
        };
        let Some(r) = bar.renderer.take() else {
            return;
        };
        (
            r,
            icons,
            pal,
            bar.layout.clone(),
            bar.items.clone(),
            bar.hover,
            cfg,
        )
    };

    let s = layout.scale;
    let mut retry_needed = false;
    if renderer.begin_draw().is_ok() {
        renderer.set_use_squircles(pal.use_squircles);
        renderer.clear(Rgba::rgb_u8(0, 0, 0, 0.0));

        let bar_rect = RectF::new(0.0, 0.0, layout.bar_w, layout.bar_h);
        renderer.fill_rounded_gradient_v(bar_rect, 0.0, pal.bar_top, pal.bar_bot);
        let sheen_h = (16.0 * s).min(layout.bar_h * 0.5);
        renderer.fill_rounded_gradient_v(
            RectF::new(0.0, 1.0, layout.bar_w, sheen_h),
            0.0,
            pal.sheen_top,
            pal.sheen_top.with_alpha(0.0),
        );
        let line_y = match cfg.position {
            TaskbarPosition::Bottom => 0.5,
            TaskbarPosition::Top => layout.bar_h - 0.5,
        };
        renderer.draw_line(0.0, line_y, layout.bar_w, line_y, pal.rim_top, 1.0);

        draw_hover_tile(
            &renderer,
            layout.start_rect,
            matches!(hover, Some(BarHitTarget::Start)),
            false,
            &pal,
            s,
        );
        draw_start_logo(&renderer, layout.start_rect, &pal, s);

        for (idx, r) in layout.app_rects.iter().enumerate() {
            let Some(item) = items.get(idx) else {
                break;
            };
            let hovered = matches!(hover, Some(BarHitTarget::AppItem(h)) if h == idx);
            draw_hover_tile(&renderer, *r, hovered, item.is_active, &pal, s);

            let icon_sz = (24.0 * s).round();
            let ix = (r.x + (r.w - icon_sz) * 0.5).round();
            let iy = (r.y + (r.h - icon_sz) * 0.5 - 1.0 * s).round();
            let icon_rc = RectF::new(ix, iy, icon_sz, icon_sz);
            let mut drew_icon = false;
            if let Some(store) = &icons {
                let src = item.icon_source().unwrap_or("");
                let aumid = item.icon_aumid();
                let hwnd_fb = item.primary_hwnd();
                if let Some((ckey, px)) =
                    store.get_or_queue(&item.key, src, aumid, hwnd_fb, icon_sz as i32)
                {
                    if let Some(bmp) = renderer.get_or_upload_icon(&ckey, &px) {
                        renderer.draw_bitmap(&bmp, icon_rc, 1.0);
                        drew_icon = true;
                    }
                }
            }
            if !drew_icon {
                let badge_bg = if pal.mode == ThemeMode::Dark {
                    Rgba::rgb_u8(255, 255, 255, 0.14)
                } else {
                    Rgba::rgb_u8(0, 0, 0, 0.08)
                };
                renderer.fill_rounded_rect(icon_rc, 6.0 * s, badge_bg);
                let ch = item
                    .name
                    .chars()
                    .find(|c| c.is_alphanumeric())
                    .or_else(|| item.name.chars().next())
                    .map(|c| c.to_ascii_uppercase().to_string())
                    .unwrap_or_else(|| "•".to_string());
                renderer.draw_text(
                    &ch,
                    icon_rc,
                    12.0 * s,
                    FontKind::SemiBold,
                    Align::Center,
                    pal.text,
                    false,
                );
            }

            if !item.windows.is_empty() {
                let pill_w = if item.is_active { 16.0 * s } else { 6.0 * s }.round();
                let pill_h = (3.0 * s).round().max(2.0);
                let pill_x = (r.x + (r.w - pill_w) * 0.5).round();
                let pill_y = (r.y + r.h - pill_h - 1.5 * s).round();
                let pill_col = if item.is_flashing {
                    pal.pill_flash
                } else if item.is_active {
                    pal.pill_active
                } else {
                    pal.pill_inactive
                };
                renderer.fill_rounded_rect(
                    RectF::new(pill_x, pill_y, pill_w, pill_h),
                    pill_h * 0.5,
                    pill_col,
                );
            }
        }

        let clk_r = layout.clock_rect;
        draw_hover_tile(
            &renderer,
            clk_r,
            matches!(hover, Some(BarHitTarget::Clock)),
            false,
            &pal,
            s,
        );
        let (t_str, d_str) = current_clock_strings(cfg.use_24h_clock, cfg.show_clock_seconds);
        let half_c = clk_r.h * 0.5;
        renderer.draw_text(
            &t_str,
            RectF::new(clk_r.x, clk_r.y + 2.0 * s, clk_r.w - 6.0 * s, half_c),
            11.5 * s,
            FontKind::Medium,
            Align::Right,
            pal.text,
            false,
        );
        renderer.draw_text(
            &d_str,
            RectF::new(
                clk_r.x,
                clk_r.y + half_c - 2.0 * s,
                clk_r.w - 6.0 * s,
                half_c,
            ),
            10.5 * s,
            FontKind::Regular,
            Align::Right,
            pal.muted,
            false,
        );

        retry_needed = renderer.end_draw().unwrap_or(false);
    }

    if retry_needed {
        renderer.release_target();
    }
    let should_invalidate = {
        let mut bars = secondary_lock().lock();
        if let Some(bar) = bars.iter_mut().find(|b| b.hwnd.0 == target_hwnd.0) {
            if retry_needed {
                bar.recreate_retries = bar.recreate_retries.saturating_add(1);
                let ok = bar.recreate_retries <= MAX_D2D_RECREATE_RETRIES;
                bar.renderer = Some(renderer);
                ok
            } else {
                bar.recreate_retries = 0;
                bar.renderer = Some(renderer);
                false
            }
        } else {
            false
        }
    };
    if should_invalidate {
        invalidate_hwnd(target_hwnd);
    }
}

unsafe extern "system" fn secondary_bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            let mut renderer = {
                let mut bars = secondary_lock().lock();
                bars.iter_mut()
                    .find(|b| b.hwnd.0 == hwnd.0)
                    .and_then(|b| b.renderer.take())
            };
            if let Some(r) = renderer.as_mut() {
                let _ = r.resize(w, h);
            }
            if let Some(bar) = secondary_lock()
                .lock()
                .iter_mut()
                .find(|b| b.hwnd.0 == hwnd.0)
            {
                bar.recreate_retries = 0;
                bar.renderer = renderer;
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            paint_secondary_bar(hwnd);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let (need_track, hover_changed) = {
                let mut bars = secondary_lock().lock();
                let Some(bar) = bars.iter_mut().find(|b| b.hwnd.0 == hwnd.0) else {
                    return LRESULT(0);
                };
                let nt = !bar.tracking_mouse;
                bar.tracking_mouse = true;
                let hit = bar.layout.hit_test(x, y);
                let hc = bar.hover != Some(hit);
                if hc {
                    bar.hover = Some(hit);
                }
                (nt, hc)
            };
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if hover_changed {
                invalidate_hwnd(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let changed = {
                let mut bars = secondary_lock().lock();
                if let Some(bar) = bars.iter_mut().find(|b| b.hwnd.0 == hwnd.0) {
                    bar.tracking_mouse = false;
                    bar.hover.take().is_some()
                } else {
                    false
                }
            };
            if changed {
                invalidate_hwnd(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let fg_raw = GetForegroundWindow().0 as isize;
            let action = {
                let bars = secondary_lock().lock();
                bars.iter().find(|b| b.hwnd.0 == hwnd.0).map(|bar| {
                    let hit = bar.layout.hit_test(x, y);
                    (hit, bar.bar_rect, bar.scale, bar.items.clone())
                })
            };
            let Some((hit, bar_rc, scale, items)) = action else {
                return LRESULT(0);
            };
            let (cfg, pal, primary_hwnd) = {
                let g = bar_lock().lock();
                (g.cfg.clone(), g.palette, g.hwnd)
            };
            match hit {
                BarHitTarget::Start => {
                    hide_flyout();
                    toggle_quicksearch_start(&cfg);
                }
                BarHitTarget::Clock => {
                    let ax = bar_rc.left + x as i32;
                    toggle_flyout(
                        FlyoutKind::Calendar,
                        bar_rc,
                        ax,
                        cfg.position,
                        scale,
                        cfg,
                        pal,
                        items,
                    );
                }
                BarHitTarget::AppItem(idx) => {
                    if let Some(item) = items.get(idx) {
                        if item.windows.is_empty() {
                            hide_flyout();
                            if let Some(pin) = &item.pinned {
                                launch_app(&pin.target, &pin.args, &cfg);
                            }
                        } else if item.windows.len() == 1 {
                            hide_flyout();
                            let wh = item.windows[0].hwnd;
                            let was_active = (wh == fg_raw) || item.windows[0].is_active;
                            bar_lock().lock().flashing_hwnds.remove(&wh);
                            activate_or_toggle_window(wh, true, was_active);
                            refresh_windows_and_repaint(primary_hwnd);
                        } else {
                            let ax = secondary_lock()
                                .lock()
                                .iter()
                                .find(|b| b.hwnd.0 == hwnd.0)
                                .and_then(|b| b.layout.app_rects.get(idx))
                                .map(|r| bar_rc.left + (r.x + r.w * 0.5).round() as i32)
                                .unwrap_or(bar_rc.left + x as i32);
                            toggle_flyout(
                                FlyoutKind::WindowGroup {
                                    item_key: item.key.clone(),
                                },
                                bar_rc,
                                ax,
                                cfg.position,
                                scale,
                                cfg,
                                pal,
                                items,
                            );
                        }
                    }
                }
                _ => {
                    hide_flyout();
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let hit = secondary_lock()
                .lock()
                .iter()
                .find(|b| b.hwnd.0 == hwnd.0)
                .map(|b| b.layout.hit_test(x, y));
            let (pos, primary_hwnd) = {
                let g = bar_lock().lock();
                (g.cfg.position, g.hwnd)
            };
            hide_flyout();
            match hit {
                Some(BarHitTarget::Start) => show_winx_menu(primary_hwnd, pos),
                _ => show_bar_context_menu(primary_hwnd),
            }
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn run_taskbar() {
    let cfg = Config::load_or_create();
    let mut pins = load_pinned();
    let resolved_changed = resolve_pin_targets(&mut pins);
    if deduplicate_pins(&mut pins) || resolved_changed {
        save_pinned(&pins);
    }
    let tray_prefs = load_tray_prefs();

    let preset = load_shared_theme_preset().unwrap_or_default();
    let (sys_mode, accent_rgb) = read_system_theme_and_accent();
    let palette = TaskbarPalette::from_preset(preset, sys_mode, accent_rgb);
    enable_dark_win32_menus(palette.mode == ThemeMode::Dark);

    // Clean up any leftover HKCU 3-finger swipe backup from earlier builds (pure registry).
    restore_native_three_finger_setting();

    let init_monitors = enumerate_monitors();
    let init_rc = init_monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| init_monitors.first())
        .map(|m| expected_bar_rect_for_monitor(m.rc_monitor, cfg.position, cfg.height_px))
        .unwrap_or(RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: cfg.height_px.max(24),
        });

    let _native_guard = NativeTaskbarGuard::new(cfg.hide_native_taskbar);

    let class_w = to_wide("RustTaskbarClass");
    let title_w = to_wide("RustTaskbar");

    let hwnd = unsafe {
        let hinst = module_handle();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(bar_wnd_proc),
            hInstance: hinst.into(),
            hIcon: load_embedded_app_icon(32),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            init_rc.left,
            init_rc.top,
            (init_rc.right - init_rc.left).max(1),
            (init_rc.bottom - init_rc.top).max(24),
            None,
            None,
            hinst,
            None,
        )
        .unwrap_or_default()
    };

    if hwnd.0.is_null() {
        return;
    }

    let icons = Arc::new(AsyncIconStore::new(hwnd, WM_APP_ICON_READY));
    let worker = SysWorkerHandle::spawn(hwnd);
    let tray = TrayManager::new(hwnd, WM_APP_TRAY_UPDATED, &cfg);
    {
        let worker_for_balloon = Arc::clone(&worker);
        tray.set_balloon_callback(Box::new(move |app_name, title, body| {
            worker_for_balloon.send(SysCmd::PushLocalNotification {
                app_name,
                title,
                body,
                source: NotificationSource::TrayBalloon,
            });
        }));
    }
    let initial_promoted = compute_effective_promoted_tray(Some(&tray), &cfg, &tray_prefs);

    let renderer = D2dRenderer::new(hwnd).ok();
    let taskbar_created_msg =
        unsafe { RegisterWindowMessageW(PCWSTR(to_wide("TaskbarCreated").as_ptr())) };
    let shellhook_msg = unsafe { RegisterWindowMessageW(PCWSTR(to_wide("SHELLHOOK").as_ptr())) };
    let winlite_theme_msg =
        unsafe { RegisterWindowMessageW(PCWSTR(to_wide(WINLITE_THEME_BROADCAST_MSG).as_ptr())) };
    let winlite_config_msg =
        unsafe { RegisterWindowMessageW(PCWSTR(to_wide(WINLITE_CONFIG_BROADCAST_MSG).as_ptr())) };

    let (init_time, init_date) = current_clock_strings(cfg.use_24h_clock, cfg.show_clock_seconds);

    {
        let mut g = bar_lock().lock();
        g.hwnd = hwnd;
        g.cfg = cfg.clone();
        g.palette = palette;
        g.pins = pins;
        g.tray_prefs = tray_prefs;
        g.promoted_tray = initial_promoted;
        g.last_clock_text = init_time;
        g.last_date_text = init_date;
        g.renderer = renderer;
        g.icons = Some(Arc::clone(&icons));
        g.worker = Some(Arc::clone(&worker));
        g.tray = Some(Arc::clone(&tray));
        g.appbar = Some(AppBarRegistration::new(hwnd));
        g.taskbar_created_msg = taskbar_created_msg;
        g.shellhook_msg = shellhook_msg;
        g.winlite_theme_msg = winlite_theme_msg;
        g.winlite_config_msg = winlite_config_msg;
    }

    apply_acrylic_backdrop(
        hwnd,
        palette.mode,
        palette.backdrop,
        false,
        palette.dwm_border_colorref,
    );
    let _flyout_hwnd = create_flyout_window(
        hwnd,
        Arc::clone(&icons),
        palette,
        Arc::clone(&worker),
        Arc::clone(&tray),
    );
    let _osd_hwnd = create_osd_window(palette);
    let _tooltip_hwnd = create_tooltip_window(palette);
    TB_BAR_HWND_RAW.store(hwnd.0 as isize, Ordering::Release);
    sync_taskview_interception(cfg.replace_task_view, cfg.replace_alt_tab);
    let _watcher = WinEventWatcher::start_with_events(
        hwnd,
        WM_APP_WINDOWS_DIRTY,
        WM_APP_NATIVE_TRAY_SHOWN,
        WM_APP_FULLSCREEN_CHECK,
    );

    dock_bar_to_primary_monitor(hwnd);
    refresh_windows_and_repaint(hwnd);
    sync_secondary_bars();
    worker.send(SysCmd::RefreshBarStatus);
    worker.send(SysCmd::RefreshNotifications);

    if cfg.freeze_widgets || cfg.freeze_shell_experience_host {
        let fw = cfg.freeze_widgets;
        let fs = cfg.freeze_shell_experience_host;
        std::thread::spawn(move || {
            let _ = shell_guardian::enforce(fw, fs);
        });
    }

    unsafe {
        let _ = SetTimer(hwnd, TIMER_CLOCK_STATUS, 1000, None);
        let _ = SetTimer(hwnd, TIMER_GUARDIAN, 5000, None);
        let _ = SetTimer(hwnd, TIMER_FULLSCREEN_CHECK, 2000, None);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    trim_working_set();

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    destroy_tooltip_window();
    destroy_secondary_bars();
    let worker_opt = bar_lock().lock().worker.take();
    if let Some(w) = worker_opt {
        w.shutdown();
    }
    sys_info::restore_night_light_if_active();
    shell_guardian::resume_all();
    let appbar_opt = bar_lock().lock().appbar.take();
    if let Some(mut ab) = appbar_opt {
        ab.unregister();
    }
    let tray_opt = bar_lock().lock().tray.clone();
    if let Some(t) = tray_opt {
        t.shutdown();
    }
    ensure_native_taskbars_restored();
}

fn draw_app_item(
    renderer: &mut D2dRenderer,
    icons: Option<&Arc<AsyncIconStore>>,
    item: &TaskbarItem,
    r: RectF,
    hovered: bool,
    is_dragged: bool,
    pal: &TaskbarPalette,
    s: f32,
) {
    if is_dragged {
        let rad = 9.0 * s;
        renderer.draw_liquid_glass_panel(
            r,
            rad,
            pal.selected_top,
            pal.selected_bot,
            pal.sheen_top,
            pal.accent,
            pal.accent.with_alpha(0.75),
            pal.accent.with_alpha(0.5),
        );
    } else {
        draw_hover_tile(renderer, r, hovered, item.is_active, pal, s);
    }

    let icon_sz = (24.0 * s).round();
    let ix = (r.x + (r.w - icon_sz) * 0.5).round();
    let iy = (r.y + (r.h - icon_sz) * 0.5 - 1.0 * s).round();
    let icon_rc = RectF::new(ix, iy, icon_sz, icon_sz);
    let mut drew_icon = false;
    if let Some(store) = icons {
        let src = item.icon_source().unwrap_or("");
        let aumid = item.icon_aumid();
        let hwnd_fb = item.primary_hwnd();
        if let Some((ckey, px)) =
            store.get_or_queue(&item.key, src, aumid, hwnd_fb, icon_sz as i32)
        {
            if let Some(bmp) = renderer.get_or_upload_icon(&ckey, &px) {
                renderer.draw_bitmap(&bmp, icon_rc, 1.0);
                drew_icon = true;
            }
        }
    }
    if !drew_icon {
        let badge_bg = if pal.mode == ThemeMode::Dark {
            Rgba::rgb_u8(255, 255, 255, 0.14)
        } else {
            Rgba::rgb_u8(0, 0, 0, 0.08)
        };
        renderer.fill_rounded_rect(icon_rc, 6.0 * s, badge_bg);
        let ch = item
            .name
            .chars()
            .find(|c| c.is_alphanumeric())
            .or_else(|| item.name.chars().next())
            .map(|c| c.to_ascii_uppercase().to_string())
            .unwrap_or_else(|| "•".to_string());
        renderer.draw_text(
            &ch,
            icon_rc,
            12.0 * s,
            FontKind::SemiBold,
            Align::Center,
            pal.text,
            false,
        );
    }

    if !item.windows.is_empty() {
        let pill_w = if item.is_active { 16.0 * s } else { 6.0 * s }.round();
        let pill_h = (3.0 * s).round().max(2.0);
        let pill_x = (r.x + (r.w - pill_w) * 0.5).round();
        let pill_y = (r.y + r.h - pill_h - 1.5 * s).round();
        let pill_col = if item.is_flashing {
            pal.pill_flash
        } else if item.is_active {
            pal.pill_active
        } else {
            pal.pill_inactive
        };
        if item.is_active || item.is_flashing {
            renderer.fill_radial_glow(
                pill_x + pill_w * 0.5,
                pill_y + pill_h * 0.5,
                pill_w * 0.85,
                5.5 * s,
                pill_col.with_alpha(0.38),
                pill_col.with_alpha(0.0),
            );
        }
        renderer.fill_rounded_rect(
            RectF::new(pill_x, pill_y, pill_w, pill_h),
            pill_h * 0.5,
            pill_col,
        );

        if item.windows.len() > 1 {
            renderer.fill_circle(
                (r.x + r.w - 7.0 * s).round(),
                (r.y + 7.0 * s).round(),
                2.5 * s,
                pal.pill_active,
            );
        }
    }
}

fn paint_bar() {
    let (
        hwnd,
        mut renderer,
        icons,
        tray,
        pal,
        layout,
        items,
        promoted_tray,
        hover,
        wifi,
        audio,
        battery,
        keyboard,
        media,
        radio,
        cfg,
        pin_count,
        drag_pin,
        drag_moved,
        drag_cursor_x,
        drag_preview,
    ) = {
        let mut g = bar_lock().lock();
        let Some(r) = g.renderer.take() else {
            return;
        };
        (
            g.hwnd,
            r,
            g.icons.clone(),
            g.tray.clone(),
            g.palette,
            g.layout.clone(),
            g.items.clone(),
            g.promoted_tray.clone(),
            g.hover,
            g.wifi.clone(),
            g.audio.clone(),
            g.battery.clone(),
            g.keyboard.clone(),
            g.media.clone(),
            g.radio.clone(),
            g.cfg.clone(),
            g.pins.len(),
            g.drag_pin_idx,
            g.drag_moved,
            g.drag_cursor_x,
            g.drag_preview_idx,
        )
    };

    let (t_str, d_str) = current_clock_strings(cfg.use_24h_clock, cfg.show_clock_seconds);
    let (unread_count, dnd_enabled) = notification_badge_status();

    let s = layout.scale;
    let mut retry_needed = false;
    if renderer.begin_draw().is_ok() {
        renderer.set_use_squircles(pal.use_squircles);
        renderer.clear(Rgba::rgb_u8(0, 0, 0, 0.0));

        let bar_rect = RectF::new(0.0, 0.0, layout.bar_w, layout.bar_h);
        renderer.fill_rounded_gradient_v(bar_rect, 0.0, pal.bar_top, pal.bar_bot);
        let sheen_h = (16.0 * s).min(layout.bar_h * 0.5);
        renderer.fill_rounded_gradient_v(
            RectF::new(0.0, 1.0, layout.bar_w, sheen_h),
            0.0,
            pal.sheen_top,
            pal.sheen_top.with_alpha(0.0),
        );

        let line_y = match cfg.position {
            TaskbarPosition::Bottom => 0.5,
            TaskbarPosition::Top => layout.bar_h - 0.5,
        };
        renderer.draw_line(0.0, line_y, layout.bar_w, line_y, pal.rim_top, 1.0);

        // 1. Start button
        draw_hover_tile(
            &renderer,
            layout.start_rect,
            matches!(hover, Some(BarHitTarget::Start)),
            false,
            &pal,
            s,
        );
        draw_start_logo(&renderer, layout.start_rect, &pal, s);

        // 2. Task View button
        if let Some(tv_r) = layout.task_view_rect {
            let active_tv = is_flyout_visible_kind(&FlyoutKind::TaskView);
            draw_hover_tile(
                &renderer,
                tv_r,
                matches!(hover, Some(BarHitTarget::TaskView)),
                active_tv,
                &pal,
                s,
            );
            draw_task_view_logo(&renderer, tv_r, &pal, s);
        }

        // 3. Pinned + running app icons (with animated drag-to-reorder offsets)
        let effective_pin_count = pin_count.min(layout.app_rects.len());
        let drag_offsets = if drag_moved {
            if let (Some(src), Some(dst)) = (drag_pin, drag_preview) {
                let slot_step = (40.0 * s).round() + (4.0 * s).round();
                Some(compute_drag_visual_offsets(
                    effective_pin_count,
                    src,
                    dst.min(effective_pin_count.saturating_sub(1)),
                    slot_step,
                ))
            } else {
                None
            }
        } else {
            None
        };

        let mut dragged_draw: Option<(usize, RectF)> = None;
        for (idx, r) in layout.app_rects.iter().enumerate() {
            let Some(item) = items.get(idx) else {
                break;
            };
            if drag_moved && drag_pin == Some(idx) {
                let lifted_x = (drag_cursor_x - r.w * 0.5).round();
                let lifted_y = (r.y - 2.0 * s).round();
                dragged_draw = Some((idx, RectF::new(lifted_x, lifted_y, r.w, r.h)));
                continue;
            }
            let x_off = drag_offsets
                .as_ref()
                .and_then(|o| o.get(idx).copied())
                .unwrap_or(0.0);
            let shifted = RectF::new((r.x + x_off).round(), r.y.round(), r.w, r.h);
            let hovered = !drag_moved && matches!(hover, Some(BarHitTarget::AppItem(h)) if h == idx);
            draw_app_item(&mut renderer, icons.as_ref(), item, shifted, hovered, false, &pal, s);
        }

        if let Some((src_idx, lifted_r)) = dragged_draw {
            if let Some(item) = items.get(src_idx) {
                draw_app_item(&mut renderer, icons.as_ref(), item, lifted_r, true, true, &pal, s);
            }
        }

        // 4. Right Tray Cluster
        if cfg.show_media_player {
            let (eff_media, _) = effective_media_status(&media, &radio);
            draw_media_widget(&renderer, &layout, &eff_media, hover, &pal, s);
        }
        // 4a. Tray chevron ^
        if let Some(chev_r) = layout.chevron_rect {
            let active = is_flyout_visible_kind(&FlyoutKind::TrayOverflow);
            draw_hover_tile(
                &renderer,
                chev_r,
                matches!(hover, Some(BarHitTarget::TrayChevron)),
                active,
                &pal,
                s,
            );
            renderer.draw_text(
                "\u{E70E}",
                chev_r,
                11.0 * s,
                FontKind::Glyph,
                Align::Center,
                pal.text,
                false,
            );
        }

        // 4a-bis. Promoted tray icons
        for (idx, tr) in layout.tray_icon_rects.iter().enumerate() {
            let Some(entry) = promoted_tray.get(idx) else {
                break;
            };
            let hovered = matches!(hover, Some(BarHitTarget::TrayIcon(h)) if h == idx);
            draw_hover_tile(&renderer, *tr, hovered, false, &pal, s);

            let icon_sz = (16.0 * s).round();
            let ix = (tr.x + (tr.w - icon_sz) * 0.5).round();
            let iy = (tr.y + (tr.h - icon_sz) * 0.5).round();
            let icon_rc = RectF::new(ix, iy, icon_sz, icon_sz);

            let mut drew_icon = false;
            if let Some(tm) = &tray {
                if let Some((ckey, px)) = tm.get_live_icon_pixels(entry) {
                    if let Some(bmp) = renderer.get_or_upload_icon(&ckey, &px) {
                        renderer.draw_bitmap_fit(&bmp, icon_rc, 1.0);
                        drew_icon = true;
                    }
                }
            }
            if !drew_icon && !entry.exe_path.is_empty() {
                if let Some(store) = &icons {
                    let cache_key = format!("tray:{}", entry.key);
                    if let Some((ckey, px)) =
                        store.get_or_queue(&cache_key, &entry.exe_path, None, None, icon_sz as i32)
                    {
                        if let Some(bmp) = renderer.get_or_upload_icon(&ckey, &px) {
                            renderer.draw_bitmap_fit(&bmp, icon_rc, 1.0);
                            drew_icon = true;
                        }
                    }
                }
            }
            if !drew_icon {
                let ch = entry
                    .name
                    .chars()
                    .next()
                    .map(|c| c.to_ascii_uppercase().to_string())
                    .unwrap_or_else(|| "•".to_string());
                renderer.draw_text(
                    &ch,
                    icon_rc,
                    11.0 * s,
                    FontKind::Medium,
                    Align::Center,
                    pal.muted,
                    false,
                );
            }
        }

        // 4b. Keyboard layout
        if let Some(kb_r) = layout.keyboard_rect {
            let active = is_flyout_visible_kind(&FlyoutKind::KeyboardLayouts);
            draw_hover_tile(
                &renderer,
                kb_r,
                matches!(hover, Some(BarHitTarget::KeyboardLayout)),
                active,
                &pal,
                s,
            );
            let half_h = kb_r.h * 0.5;
            renderer.draw_text(
                &keyboard.lang_short,
                RectF::new(kb_r.x, (kb_r.y + 2.0 * s).round(), kb_r.w, half_h),
                10.5 * s,
                FontKind::Regular,
                Align::Center,
                pal.text,
                false,
            );
            renderer.draw_text(
                &keyboard.region_short,
                RectF::new(kb_r.x, (kb_r.y + half_h - 2.0 * s).round(), kb_r.w, half_h),
                10.5 * s,
                FontKind::Regular,
                Align::Center,
                pal.text,
                false,
            );
        }

        // 4c. Quick Settings pill (Wi-Fi + Volume + Battery)
        let qs_r = layout.quick_settings_rect;
        let qs_active = is_flyout_visible_kind(&FlyoutKind::QuickSettings);
        draw_hover_tile(
            &renderer,
            qs_r,
            matches!(hover, Some(BarHitTarget::QuickSettings)),
            qs_active,
            &pal,
            s,
        );
        let slot_count = if battery.present { 3.0 } else { 2.0 };
        let slot_w = (qs_r.w - 8.0 * s) / slot_count;
        let gx0 = qs_r.x + 4.0 * s;
        renderer.draw_text(
            wifi_glyph(&wifi),
            RectF::new(gx0, qs_r.y, slot_w, qs_r.h),
            13.5 * s,
            FontKind::Glyph,
            Align::Center,
            pal.text,
            false,
        );
        renderer.draw_text(
            volume_glyph(&audio),
            RectF::new(gx0 + slot_w, qs_r.y, slot_w, qs_r.h),
            13.5 * s,
            FontKind::Glyph,
            Align::Center,
            pal.text,
            false,
        );
        if battery.present {
            draw_vector_battery(
                &renderer,
                RectF::new(gx0 + slot_w * 2.0, qs_r.y, slot_w, qs_r.h),
                &battery,
                &pal,
                s,
            );
        }

        // 4d. Clock & Date (+ unread notification dot / DND badge)
        let clk_r = layout.clock_rect;
        let clk_active = is_flyout_visible_kind(&FlyoutKind::Calendar);
        draw_hover_tile(
            &renderer,
            clk_r,
            matches!(hover, Some(BarHitTarget::Clock)),
            clk_active,
            &pal,
            s,
        );
        let has_badge = dnd_enabled || unread_count > 0;
        let time_right_pad = if dnd_enabled {
            13.0 * s
        } else if has_badge {
            10.0 * s
        } else {
            6.0 * s
        };
        let half_c = clk_r.h * 0.5;
        renderer.draw_text(
            &t_str,
            RectF::new(
                clk_r.x,
                (clk_r.y + 2.0 * s).round(),
                (clk_r.w - time_right_pad).max(1.0),
                half_c,
            ),
            11.5 * s,
            FontKind::Medium,
            Align::Right,
            pal.text,
            false,
        );
        renderer.draw_text(
            &d_str,
            RectF::new(
                clk_r.x,
                (clk_r.y + half_c - 2.0 * s).round(),
                (clk_r.w - 6.0 * s).max(1.0),
                half_c,
            ),
            10.5 * s,
            FontKind::Regular,
            Align::Right,
            pal.muted,
            false,
        );
        if dnd_enabled {
            renderer.draw_text(
                "\u{EA8F}",
                RectF::new(
                    (clk_r.x + clk_r.w - 11.0 * s).round(),
                    (clk_r.y + 2.0 * s).round(),
                    10.0 * s,
                    11.0 * s,
                ),
                8.5 * s,
                FontKind::Glyph,
                Align::Center,
                pal.muted,
                false,
            );
        } else if unread_count > 0 {
            let dot_x = (clk_r.x + clk_r.w - 4.5 * s).round();
            let dot_y = (clk_r.y + 5.5 * s).round();
            renderer.fill_radial_glow(
                dot_x,
                dot_y,
                5.0 * s,
                5.0 * s,
                pal.accent.with_alpha(0.35),
                pal.accent.with_alpha(0.0),
            );
            renderer.fill_circle(dot_x, dot_y, 2.5 * s, pal.accent);
        }

        // 4e. Show Desktop sliver
        if matches!(hover, Some(BarHitTarget::ShowDesktop)) {
            let sd_r = layout.show_desktop_rect;
            renderer.draw_line(
                (sd_r.x + 1.0).round(),
                (8.0 * s).round(),
                (sd_r.x + 1.0).round(),
                (sd_r.h - 8.0 * s).round(),
                pal.muted,
                1.0,
            );
        }

        retry_needed = renderer.end_draw().unwrap_or(false);
    }

    if retry_needed {
        renderer.release_target();
    }
    let should_invalidate = {
        let mut g = bar_lock().lock();
        g.last_clock_text = t_str;
        g.last_date_text = d_str;
        g.last_notif_badge = (unread_count, dnd_enabled);
        if retry_needed {
            g.recreate_retries = g.recreate_retries.saturating_add(1);
            let ok = g.recreate_retries <= MAX_D2D_RECREATE_RETRIES;
            g.renderer = Some(renderer);
            ok
        } else {
            g.recreate_retries = 0;
            g.renderer = Some(renderer);
            false
        }
    };
    if should_invalidate {
        invalidate_hwnd(hwnd);
    }
}

fn draw_media_widget(
    renderer: &D2dRenderer,
    layout: &BarLayout,
    media: &MediaStatus,
    hover: Option<BarHitTarget>,
    pal: &TaskbarPalette,
    s: f32,
) {
    let Some(m) = layout.media_rect else {
        return;
    };
    let flyout_open = is_flyout_visible_kind(&FlyoutKind::Media);

    // Compact idle [♪] button when nothing is playing yet.
    let (Some(prev_r), Some(play_r), Some(next_r)) = (
        layout.media_prev_rect,
        layout.media_play_rect,
        layout.media_next_rect,
    ) else {
        draw_hover_tile(
            renderer,
            m,
            matches!(hover, Some(BarHitTarget::MediaBody)),
            flyout_open,
            pal,
            s,
        );
        renderer.draw_text(
            "\u{E8D6}",
            m,
            15.0 * s,
            FontKind::Glyph,
            Align::Center,
            if flyout_open { pal.accent } else { pal.text },
            false,
        );
        return;
    };

    let pill_r = (8.0 * s).round();
    let bg = if flyout_open || matches!(hover, Some(BarHitTarget::MediaBody)) {
        pal.hover_tile
    } else {
        pal.card_top.with_alpha(pal.card_top.a * 0.72)
    };
    renderer.fill_rounded_rect(m, pill_r, bg);
    renderer.stroke_rounded_rect(
        m.inset(0.5, 0.5),
        (pill_r - 0.5).max(0.0),
        if flyout_open {
            pal.accent.with_alpha(0.65)
        } else {
            pal.rim_mid
        },
        1.0,
    );

    let icon_w = (22.0 * s).round();
    let note_r = RectF::new(m.x + (5.0 * s).round(), m.y, icon_w, m.h);
    let note_col = if media.is_playing {
        pal.accent
    } else {
        pal.muted
    };
    renderer.draw_text(
        "\u{E8D6}",
        note_r,
        13.0 * s,
        FontKind::Glyph,
        Align::Center,
        note_col,
        false,
    );

    let text_x = note_r.x + note_r.w + (2.0 * s).round();
    let text_w = (prev_r.x - (4.0 * s).round() - text_x).max(0.0);
    if text_w > 12.0 {
        let title_str = if !media.title.trim().is_empty() {
            media.title.as_str()
        } else if !media.source_app.trim().is_empty() {
            media.source_app.as_str()
        } else {
            "Media"
        };
        if !media.artist.trim().is_empty() {
            let line_h = (m.h * 0.44).round();
            let top_y = m.y + (m.h * 0.08).round();
            renderer.draw_text(
                title_str,
                RectF::new(text_x, top_y, text_w, line_h),
                11.0 * s,
                FontKind::SemiBold,
                Align::Left,
                pal.text,
                true,
            );
            renderer.draw_text(
                &media.artist,
                RectF::new(text_x, top_y + line_h - (1.0 * s).round(), text_w, line_h),
                9.5 * s,
                FontKind::Regular,
                Align::Left,
                pal.muted,
                true,
            );
        } else {
            renderer.draw_text(
                title_str,
                RectF::new(text_x, m.y, text_w, m.h),
                11.0 * s,
                FontKind::SemiBold,
                Align::Left,
                pal.text,
                true,
            );
        }
    }

    let btn_r = (5.0 * s).round();
    let draw_btn = |r: RectF, glyph: &str, size: f32, hovered: bool, accent_hover: bool| {
        if hovered {
            renderer.fill_rounded_rect(r, btn_r, pal.hover_tile);
        }
        let col = if hovered && accent_hover {
            pal.accent
        } else {
            pal.text
        };
        renderer.draw_text(glyph, r, size * s, FontKind::Glyph, Align::Center, col, false);
    };
    draw_btn(
        prev_r,
        "\u{E892}",
        11.0,
        matches!(hover, Some(BarHitTarget::MediaPrev)),
        false,
    );
    draw_btn(
        play_r,
        if media.is_playing { "\u{E769}" } else { "\u{E768}" },
        12.0,
        matches!(hover, Some(BarHitTarget::MediaPlayPause)),
        true,
    );
    draw_btn(
        next_r,
        "\u{E893}",
        11.0,
        matches!(hover, Some(BarHitTarget::MediaNext)),
        false,
    );
}

fn draw_hover_tile(
    renderer: &D2dRenderer,
    rect: RectF,
    hovered: bool,
    active: bool,
    pal: &TaskbarPalette,
    s: f32,
) {
    let rad = 9.0 * s;
    if active {
        renderer.draw_liquid_glass_panel(
            rect,
            rad,
            pal.selected_top,
            pal.selected_bot,
            pal.sheen_top.with_alpha(pal.sheen_top.a * 0.65),
            pal.rim_top,
            pal.rim_mid,
            pal.rim_bot,
        );
    } else if hovered {
        renderer.fill_rounded_gradient_v(
            rect,
            rad,
            pal.hover_tile,
            pal.hover_tile.with_alpha(pal.hover_tile.a * 0.55),
        );
        renderer.stroke_rounded_gradient_v(
            rect.inset(0.5, 0.5),
            (rad - 0.5).max(0.0),
            1.0,
            &[(0.0, pal.rim_top), (0.45, pal.rim_mid), (1.0, pal.rim_bot)],
        );
    }
}

fn mix_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    Rgba {
        r: a.r * inv + b.r * t,
        g: a.g * inv + b.g * t,
        b: a.b * inv + b.b * t,
        a: a.a * inv + b.a * t,
    }
}

fn draw_start_logo(renderer: &D2dRenderer, rect: RectF, pal: &TaskbarPalette, s: f32) {
    let total = (18.0 * s).round();
    let gap = (1.5 * s).round().max(1.0);
    let cell = ((total - gap) * 0.5).floor();
    let x0 = (rect.x + (rect.w - (cell * 2.0 + gap)) * 0.5).round();
    let y0 = (rect.y + (rect.h - (cell * 2.0 + gap)) * 0.5).round();
    let rad = (2.1 * s).max(2.0);

    let mid = mix_rgba(pal.accent, pal.accent_deep, 0.48);
    let tl_top = pal.accent;
    let tl_bot = mix_rgba(pal.accent, pal.accent_deep, 0.35);
    let tr_top = mix_rgba(pal.accent, pal.accent_deep, 0.20);
    let tr_bot = mid;
    let bl_top = mix_rgba(pal.accent, pal.accent_deep, 0.35);
    let bl_bot = mix_rgba(pal.accent, pal.accent_deep, 0.78);
    let br_top = mid;
    let br_bot = pal.accent_deep;

    renderer.fill_rounded_gradient_v(RectF::new(x0, y0, cell, cell), rad, tl_top, tl_bot);
    renderer.fill_rounded_gradient_v(
        RectF::new(x0 + cell + gap, y0, cell, cell),
        rad,
        tr_top,
        tr_bot,
    );
    renderer.fill_rounded_gradient_v(
        RectF::new(x0, y0 + cell + gap, cell, cell),
        rad,
        bl_top,
        bl_bot,
    );
    renderer.fill_rounded_gradient_v(
        RectF::new(x0 + cell + gap, y0 + cell + gap, cell, cell),
        rad,
        br_top,
        br_bot,
    );
}

fn draw_task_view_logo(renderer: &D2dRenderer, rect: RectF, pal: &TaskbarPalette, s: f32) {
    let sz = (12.0 * s).round();
    let cx = (rect.x + rect.w * 0.5).round();
    let cy = (rect.y + rect.h * 0.5).round();
    let back = RectF::new((cx - sz * 0.72).round(), (cy - sz * 0.72).round(), sz, sz);
    let front = RectF::new((cx - sz * 0.25).round(), (cy - sz * 0.25).round(), sz, sz);
    let back_col = if pal.mode == ThemeMode::Dark {
        Rgba::rgb_u8(150, 155, 165, 0.90)
    } else {
        Rgba::rgb_u8(110, 116, 128, 0.90)
    };
    let front_col = if pal.mode == ThemeMode::Dark {
        Rgba::rgb_u8(240, 244, 250, 0.98)
    } else {
        Rgba::rgb_u8(40, 44, 52, 0.98)
    };
    renderer.fill_rounded_rect(back, 2.0 * s, back_col);
    renderer.fill_rounded_rect(front, 2.0 * s, front_col);
}

fn show_tb_menu(hwnd: HWND, pos: TaskbarPosition, items: &[MenuItem]) -> Option<usize> {
    let preset = load_shared_theme_preset().unwrap_or_default();
    let (sys_mode, accent) = read_system_theme_and_accent();
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    let align = if pos == TaskbarPosition::Bottom {
        MenuAlign::BottomLeft
    } else {
        MenuAlign::TopLeft
    };
    unsafe { show_popup_menu(hwnd, pt, align, preset, sys_mode, accent, items) }
}

fn show_winx_menu(hwnd: HWND, pos: TaskbarPosition) {
    let cfg = bar_lock().lock().cfg.clone();
    let items = [
        MenuItem::action(IDM_WINX_BASE + 1, "Terminal").with_glyph("\u{E756}"),
        MenuItem::action(IDM_WINX_BASE + 2, "Task Manager").with_glyph("\u{E9D9}"),
        MenuItem::action(IDM_WINX_BASE + 4, "Rust Explorer").with_glyph("\u{E8B7}"),
        MenuItem::action(IDM_WINX_BASE + 8, "Run")
            .with_glyph("\u{E75B}")
            .with_shortcut("Win+R"),
        MenuItem::separator(),
        MenuItem::action(IDM_WINX_BASE + 14, "Win-Lite Settings").with_glyph("\u{E713}"),
        MenuItem::action(IDM_WINX_BASE + 3, "Windows Settings").with_glyph("\u{E713}"),
        MenuItem::separator(),
        MenuItem::action(IDM_WINX_BASE + 9, "Lock").with_glyph("\u{E72E}"),
        MenuItem::action(IDM_WINX_BASE + 11, "Restart").with_glyph("\u{E777}"),
        MenuItem::action(IDM_WINX_BASE + 12, "Shut down")
            .with_glyph("\u{E7E8}")
            .with_danger(true),
    ];
    let Some(cmd) = show_tb_menu(hwnd, pos, &items) else {
        return;
    };

    match cmd {
        x if x == IDM_WINX_BASE + 1 => shell_open("wt.exe", ""),
        x if x == IDM_WINX_BASE + 2 => shell_open("taskmgr.exe", ""),
        x if x == IDM_WINX_BASE + 3 => shell_open("ms-settings:", ""),
        x if x == IDM_WINX_BASE + 4 => launch_app("explorer.exe", "", &cfg),
        x if x == IDM_WINX_BASE + 5 => shell_open("ms-settings:appsfeatures", ""),
        x if x == IDM_WINX_BASE + 6 => shell_open("devmgmt.msc", ""),
        x if x == IDM_WINX_BASE + 7 => shell_open("diskmgmt.msc", ""),
        x if x == IDM_WINX_BASE + 8 => {
            shell_open("explorer.exe", "shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}")
        }
        x if x == IDM_WINX_BASE + 9 => unsafe {
            let _ = LockWorkStation();
        },
        x if x == IDM_WINX_BASE + 10 => {
            shell_open("rundll32.exe", "powrprof.dll,SetSuspendState 0,1,0")
        }
        x if x == IDM_WINX_BASE + 11 => shell_open("shutdown.exe", "/r /t 0"),
        x if x == IDM_WINX_BASE + 12 => shell_open("shutdown.exe", "/s /t 0"),
        x if x == IDM_WINX_BASE + 14 => {
            if let Some(path) = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("win-lite-settings.exe")))
            {
                if path.exists() {
                    shell_open(&path.to_string_lossy(), "--tab taskbar");
                }
            }
        }
        x if x == IDM_WINX_BASE + 13 => unsafe {
            let _ = PostMessageW(
                hwnd,
                WM_APP_FLYOUT_COMMAND,
                WPARAM(CMD_RESTORE_AND_EXIT),
                LPARAM(0),
            );
        },
        _ => {}
    }
}

fn show_bar_context_menu(hwnd: HWND) {
    let cfg = bar_lock().lock().cfg.clone();
    let items = [
        MenuItem::action(IDM_BAR_BASE + 1, "Task Manager").with_glyph("\u{E9D9}"),
        MenuItem::action(IDM_BAR_BASE + 9, "Music player")
            .with_glyph("\u{E8D6}")
            .with_checked(cfg.show_media_player),
        MenuItem::separator(),
        MenuItem::action(IDM_BAR_BASE + 8, "Taskbar settings").with_glyph("\u{E713}"),
    ];
    let Some(cmd) = show_tb_menu(hwnd, cfg.position, &items) else {
        return;
    };

    match cmd {
        x if x == IDM_BAR_BASE + 1 => shell_open("taskmgr.exe", ""),
        x if x == IDM_BAR_BASE + 2 => unsafe {
            let _ = PostMessageW(
                hwnd,
                WM_APP_FLYOUT_COMMAND,
                WPARAM(CMD_TOGGLE_ALIGNMENT),
                LPARAM(0),
            );
        },
        x if x == IDM_BAR_BASE + 3 => {
            let cfg_save = {
                let mut g = bar_lock().lock();
                g.cfg.position = match g.cfg.position {
                    TaskbarPosition::Bottom => TaskbarPosition::Top,
                    TaskbarPosition::Top => TaskbarPosition::Bottom,
                };
                g.cfg.clone()
            };
            cfg_save.save();
            dock_bar_to_primary_monitor(hwnd);
            sync_secondary_bars();
        }
        x if x == IDM_BAR_BASE + 4 => {
            let cfg_save = {
                let mut g = bar_lock().lock();
                g.cfg.use_24h_clock = !g.cfg.use_24h_clock;
                g.cfg.clone()
            };
            cfg_save.save();
            invalidate_hwnd(hwnd);
            invalidate_all_secondary_bars();
        }
        x if x == IDM_BAR_BASE + 5 => unsafe {
            let _ = PostMessageW(hwnd, WM_APP_FLYOUT_COMMAND, WPARAM(CMD_RELOAD_PINS), LPARAM(0));
        },
        x if x == IDM_BAR_BASE + 6 => unsafe {
            let _ = PostMessageW(hwnd, WM_APP_FLYOUT_COMMAND, WPARAM(CMD_OPEN_CONFIG), LPARAM(0));
        },
        x if x == IDM_BAR_BASE + 9 => {
            let (cfg_save, tray_opt, rects) = {
                let mut g = bar_lock().lock();
                g.cfg.show_media_player = !g.cfg.show_media_player;
                recompute_items_and_layout(&mut g);
                (
                    g.cfg.clone(),
                    g.tray.clone(),
                    collect_tray_icon_screen_rects(&g),
                )
            };
            cfg_save.save();
            if let Some(tray) = tray_opt {
                for (entry, screen_rc) in rects {
                    tray.report_icon_rect(&entry, screen_rc);
                }
            }
            invalidate_hwnd(hwnd);
        }
        x if x == IDM_BAR_BASE + 8 => {
            if let Some(path) = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("win-lite-settings.exe")))
            {
                if path.exists() {
                    shell_open(&path.to_string_lossy(), "--tab taskbar");
                }
            }
        }
        x if x == IDM_BAR_BASE + 7 => unsafe {
            let _ = PostMessageW(
                hwnd,
                WM_APP_FLYOUT_COMMAND,
                WPARAM(CMD_RESTORE_AND_EXIT),
                LPARAM(0),
            );
        },
        _ => {}
    }
}

fn show_app_context_menu(hwnd: HWND, item_idx: usize) {
    let (item, cfg) = {
        let g = bar_lock().lock();
        let Some(it) = g.items.get(item_idx).cloned() else {
            return;
        };
        (it, g.cfg.clone())
    };
    let is_pinned = item.pinned.is_some();
    let has_windows = !item.windows.is_empty();

    let mut items = vec![
        MenuItem::action(IDM_APP_BASE + 1, format!("Open {}", item.name)).with_glyph("\u{E8E5}"),
        MenuItem::action(
            IDM_APP_BASE + 2,
            if is_pinned { "Unpin" } else { "Pin to taskbar" },
        )
        .with_glyph(if is_pinned { "\u{E77A}" } else { "\u{E718}" }),
    ];
    if has_windows {
        items.push(MenuItem::separator());
        let close_lbl = if item.windows.len() > 1 {
            format!("Close {} windows", item.windows.len())
        } else {
            "Close window".to_string()
        };
        items.push(
            MenuItem::action(IDM_APP_BASE + 5, close_lbl)
                .with_glyph("\u{E8BB}")
                .with_danger(true),
        );
    }

    let Some(cmd) = show_tb_menu(hwnd, cfg.position, &items) else {
        return;
    };

    match cmd {
        x if x == IDM_APP_BASE + 1 => {
            if let Some(pin) = &item.pinned {
                launch_app(&pin.target, &pin.args, &cfg);
            } else if let Some(w) = item.windows.first() {
                if let Some((target, args)) =
                    w.relaunch_cmd.as_deref().and_then(parse_relaunch_command)
                {
                    launch_app(&target, &args, &cfg);
                } else {
                    launch_app(&w.exe_path, "", &cfg);
                }
            }
        }
        x if x == IDM_APP_BASE + 2 => {
            let pins_to_save = {
                let mut g = bar_lock().lock();
                if is_pinned {
                    g.pins.retain(|p| p.id != item.key);
                } else if let Some(w) = item.windows.first() {
                    let (target, args) = w
                        .relaunch_cmd
                        .as_deref()
                        .and_then(parse_relaunch_command)
                        .unwrap_or_else(|| (w.exe_path.clone(), String::new()));
                    let icon_path = w
                        .relaunch_icon
                        .clone()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| w.exe_path.clone());
                    if !target.is_empty() {
                        g.pins.push(PinnedApp {
                            id: item.key.clone(),
                            name: item.name.clone(),
                            target,
                            args,
                            icon_path,
                            aumid: w.aumid.clone(),
                        });
                    }
                }
                recompute_items_and_layout(&mut g);
                g.pins.clone()
            };
            save_pinned(&pins_to_save);
            report_promoted_tray_rects();
            invalidate_hwnd(hwnd);
        }
        x if x == IDM_APP_BASE + 3 => {
            let pins_to_save = {
                let mut g = bar_lock().lock();
                if let Some(pos) = g.pins.iter().position(|p| p.id == item.key) {
                    if pos > 0 {
                        g.pins.swap(pos, pos - 1);
                        recompute_items_and_layout(&mut g);
                        Some(g.pins.clone())
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(pins) = pins_to_save {
                save_pinned(&pins);
                invalidate_hwnd(hwnd);
            }
        }
        x if x == IDM_APP_BASE + 4 => {
            let pins_to_save = {
                let mut g = bar_lock().lock();
                if let Some(pos) = g.pins.iter().position(|p| p.id == item.key) {
                    if pos + 1 < g.pins.len() {
                        g.pins.swap(pos, pos + 1);
                        recompute_items_and_layout(&mut g);
                        Some(g.pins.clone())
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(pins) = pins_to_save {
                save_pinned(&pins);
                invalidate_hwnd(hwnd);
            }
        }
        x if x == IDM_APP_BASE + 5 => {
            for w in &item.windows {
                close_window(w.hwnd);
            }
            refresh_windows_and_repaint(hwnd);
        }
        _ => {}
    }
}

fn show_tray_icon_context_menu(hwnd: HWND, entry: TrayAppEntry, cursor_pt: POINT) {
    let (cfg, bar_rc, tray_opt) = {
        let g = bar_lock().lock();
        (g.cfg.clone(), g.bar_rect, g.tray.clone())
    };
    let mut items = vec![
        MenuItem::action(IDM_TRAY_BASE + 1, "Open / Restore").with_glyph("\u{E8E5}"),
        MenuItem::action(IDM_TRAY_BASE + 2, "Move to overflow").with_glyph("\u{E70D}"),
        MenuItem::action(IDM_TRAY_BASE + 3, "Open native tray").with_glyph("\u{E70E}"),
    ];
    if entry.running_pid.is_some() {
        items.push(MenuItem::separator());
        items.push(
            MenuItem::action(IDM_TRAY_BASE + 4, "Quit")
                .with_glyph("\u{E8BB}")
                .with_danger(true),
        );
    }

    let Some(cmd) = show_tb_menu(hwnd, cfg.position, &items) else {
        return;
    };

    match cmd {
        x if x == IDM_TRAY_BASE + 1 => {
            if let Some(tm) = tray_opt {
                let _ = tm.dispatch_click(hwnd, &entry, TrayClickKind::Left, cursor_pt);
            }
        }
        x if x == IDM_TRAY_BASE + 2 => {
            let mut prefs = bar_lock().lock().tray_prefs.clone();
            prefs.set_promoted(&entry.key, false);
            save_tray_prefs(&prefs);
            unsafe {
                let _ = PostMessageW(
                    hwnd,
                    WM_APP_FLYOUT_COMMAND,
                    WPARAM(CMD_TRAY_PREFS_CHANGED),
                    LPARAM(0),
                );
            }
        }
        x if x == IDM_TRAY_BASE + 3 => {
            bar_lock().lock().native_peek_until =
                Some(Instant::now() + Duration::from_millis(NATIVE_PEEK_SUPPRESS_MS));
            TrayManager::open_native_tray_overflow_clean(hwnd, bar_rc, cfg.hide_native_taskbar);
        }
        x if x == IDM_TRAY_BASE + 4 => {
            TrayManager::close_tray_app(entry.running_pid);
        }
        _ => {}
    }
}

fn handle_flyout_command(hwnd: HWND, cmd: usize) {
    match cmd {
        CMD_RELOAD_PINS => {
            if let Some(dir) = windows_user_pinned_dir() {
                let mut discovered = discover_default_pins_from_dir(&dir);
                resolve_pin_targets(&mut discovered);
                let _ = deduplicate_pins(&mut discovered);
                if !discovered.is_empty() {
                    let pins_to_save = {
                        let mut g = bar_lock().lock();
                        g.pins = discovered;
                        recompute_items_and_layout(&mut g);
                        g.pins.clone()
                    };
                    save_pinned(&pins_to_save);
                    report_promoted_tray_rects();
                    invalidate_hwnd(hwnd);
                }
            }
        }
        CMD_TOGGLE_ALIGNMENT => {
            let cfg_save = {
                let mut g = bar_lock().lock();
                g.cfg.alignment = match g.cfg.alignment {
                    AppAlignment::Center => AppAlignment::Left,
                    AppAlignment::Left => AppAlignment::Center,
                };
                recompute_items_and_layout(&mut g);
                g.cfg.clone()
            };
            cfg_save.save();
            report_promoted_tray_rects();
            invalidate_hwnd(hwnd);
            let (pins, items) = {
                let g = bar_lock().lock();
                (g.pins.clone(), g.items.clone())
            };
            update_secondary_bars_windows(&pins, &items, &cfg_save);
        }
        CMD_OPEN_CONFIG => {
            let path = Config::config_path().to_string_lossy().into_owned();
            shell_open("notepad.exe", &path);
        }
        CMD_REFRESH_WINDOWS => {
            refresh_windows_and_repaint(hwnd);
        }
        CMD_THEME_CHANGED => {
            let preset = load_shared_theme_preset().unwrap_or_default();
            let (sys_mode, accent) = read_system_theme_and_accent();
            let pal = TaskbarPalette::from_preset(preset, sys_mode, accent);
            enable_dark_win32_menus(pal.mode == ThemeMode::Dark);
            {
                let mut g = bar_lock().lock();
                g.palette = pal;
                g.recreate_retries = 0;
            }
            apply_acrylic_backdrop(hwnd, pal.mode, pal.backdrop, false, pal.dwm_border_colorref);
            let tip_hwnd = {
                let mut t = tooltip_lock().lock();
                t.palette = pal;
                t.recreate_retries = 0;
                t.hwnd
            };
            if !tip_hwnd.0.is_null() {
                apply_acrylic_backdrop(
                    tip_hwnd,
                    pal.mode,
                    pal.backdrop,
                    true,
                    pal.dwm_border_colorref,
                );
            }
            let sec_hwnds: Vec<HWND> = {
                let mut bars = secondary_lock().lock();
                bars.iter_mut()
                    .map(|b| {
                        b.recreate_retries = 0;
                        b.hwnd
                    })
                    .collect()
            };
            for sh in sec_hwnds {
                apply_acrylic_backdrop(sh, pal.mode, pal.backdrop, false, pal.dwm_border_colorref);
                invalidate_hwnd(sh);
            }
            update_flyout_theme(pal);
            invalidate_hwnd(hwnd);
        }
        CMD_PEEK_NATIVE_TRAY => {
            hide_flyout();
            cancel_and_hide_tooltip(hwnd);
            let (bar_rc, hide_native) = {
                let mut g = bar_lock().lock();
                g.native_peek_until =
                    Some(Instant::now() + Duration::from_millis(NATIVE_PEEK_SUPPRESS_MS));
                (g.bar_rect, g.cfg.hide_native_taskbar)
            };
            TrayManager::open_native_tray_overflow_clean(hwnd, bar_rc, hide_native);
        }
        CMD_TRAY_PREFS_CHANGED => {
            let new_prefs = load_tray_prefs();
            {
                bar_lock().lock().tray_prefs = new_prefs;
            }
            refresh_promoted_tray_and_layout(hwnd, true);
            on_flyout_tray_updated();
        }
        CMD_RESTORE_AND_EXIT => {
            hide_flyout();
            cancel_and_hide_tooltip(hwnd);
            destroy_secondary_bars();
            let tray_opt = bar_lock().lock().tray.clone();
            if let Some(t) = tray_opt {
                t.shutdown();
            }
            sys_info::restore_night_light_if_active();
            restore_native_three_finger_setting();
            shell_guardian::resume_all();
            ensure_native_taskbars_restored();
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
        _ => {}
    }
}

fn handle_quick_settings_toggle_mute(hwnd: HWND) {
    let (worker_opt, bar_rc, scale, cfg, pal, optimistic) = {
        let mut g = bar_lock().lock();
        g.audio.muted = !g.audio.muted;
        (
            g.worker.clone(),
            g.bar_rect,
            g.scale,
            g.cfg.clone(),
            g.palette,
            g.audio.clone(),
        )
    };
    if let Some(worker) = worker_opt {
        worker.send(SysCmd::ToggleMute);
    }
    if cfg.enable_osd {
        show_volume_osd(
            bar_rc,
            cfg.position,
            scale,
            pal,
            volume_glyph(&optimistic),
            optimistic.volume_pct,
            optimistic.muted,
        );
    }
    invalidate_hwnd(hwnd);
}

fn handle_quick_settings_volume_delta(hwnd: HWND, step: f32) {
    let (worker_opt, bar_rc, scale, cfg, pal, optimistic) = {
        let mut g = bar_lock().lock();
        let next_pct = (g.audio.volume_pct as f32 + step * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8;
        g.audio.volume_pct = next_pct;
        if next_pct > 0 {
            g.audio.muted = false;
        }
        (
            g.worker.clone(),
            g.bar_rect,
            g.scale,
            g.cfg.clone(),
            g.palette,
            g.audio.clone(),
        )
    };
    if let Some(worker) = worker_opt {
        worker.send(SysCmd::AdjustVolumeDelta(step));
    }
    if cfg.enable_osd {
        show_volume_osd(
            bar_rc,
            cfg.position,
            scale,
            pal,
            volume_glyph(&optimistic),
            optimistic.volume_pct,
            optimistic.muted,
        );
    }
    invalidate_hwnd(hwnd);
}

unsafe extern "system" fn bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let (tb_created, shell_msg, theme_msg, config_msg) = {
        let g = bar_lock().lock();
        (
            g.taskbar_created_msg,
            g.shellhook_msg,
            g.winlite_theme_msg,
            g.winlite_config_msg,
        )
    };

    if theme_msg != 0 && msg == theme_msg {
        handle_flyout_command(hwnd, CMD_THEME_CHANGED);
        return LRESULT(0);
    }

    if config_msg != 0 && msg == config_msg {
        let new_cfg = Config::load_or_create();
            let (
                need_redock,
                need_relayout,
                need_tray_refresh,
                need_monitors_sync,
                need_resume_shell,
                hide_tip,
                replace_tv,
                replace_at,
                hide_native_changed,
            ) = {
                let mut g = bar_lock().lock();
                let hide_chg = g.cfg.hide_native_taskbar != new_cfg.hide_native_taskbar;
                let redock = g.cfg.height_px != new_cfg.height_px
                    || g.cfg.position != new_cfg.position
                    || hide_chg;
                let tray_changed = g.cfg.show_promoted_tray_icons != new_cfg.show_promoted_tray_icons
                    || g.cfg.max_promoted_tray_icons != new_cfg.max_promoted_tray_icons
                    || g.cfg.tray_mode != new_cfg.tray_mode;
                let relayout = tray_changed
                    || g.cfg.alignment != new_cfg.alignment
                    || g.cfg.show_task_view != new_cfg.show_task_view
                    || g.cfg.show_tray_chevron != new_cfg.show_tray_chevron
                    || g.cfg.show_keyboard_layout != new_cfg.show_keyboard_layout
                    || g.cfg.show_clock_seconds != new_cfg.show_clock_seconds;
                let monitors_sync = redock || g.cfg.multi_monitor != new_cfg.multi_monitor;
                let resume = (g.cfg.freeze_widgets && !new_cfg.freeze_widgets)
                    || (g.cfg.freeze_shell_experience_host && !new_cfg.freeze_shell_experience_host);
                let hide_t = g.cfg.show_tooltips && !new_cfg.show_tooltips;
                let replace_tv = new_cfg.replace_task_view;
                let replace_at = new_cfg.replace_alt_tab;
                g.cfg = new_cfg.clone();
                if relayout && !redock {
                    recompute_items_and_layout(&mut g);
                }
                (
                    redock,
                    relayout,
                    tray_changed,
                    monitors_sync,
                    resume,
                    hide_t,
                    replace_tv,
                    replace_at,
                    if hide_chg { Some(new_cfg.hide_native_taskbar) } else { None },
                )
            };
            if let Some(hide_now) = hide_native_changed {
                if hide_now {
                    ensure_native_taskbars_hidden();
                } else {
                    ensure_native_taskbars_restored();
                }
            }
        sync_taskview_interception(replace_tv, replace_at);
        if hide_tip {
            cancel_and_hide_tooltip(hwnd);
        }
        if need_resume_shell {
            shell_guardian::resume_all();
        }
        if need_redock {
            dock_bar_to_primary_monitor(hwnd);
        }
        if need_tray_refresh {
            refresh_promoted_tray_and_layout(hwnd, true);
            on_flyout_tray_updated();
        } else if need_relayout && !need_redock {
            report_promoted_tray_rects();
        }
        if need_monitors_sync {
            sync_secondary_bars();
        } else if need_relayout {
            let (pins, items, cfg_copy) = {
                let g = bar_lock().lock();
                (g.pins.clone(), g.items.clone(), g.cfg.clone())
            };
            update_secondary_bars_windows(&pins, &items, &cfg_copy);
        }
        invalidate_hwnd(hwnd);
        return LRESULT(0);
    }

    if tb_created != 0 && msg == tb_created {
        let (hide, tray_opt) = {
            let g = bar_lock().lock();
            (g.cfg.hide_native_taskbar, g.tray.clone())
        };
        let standalone = tray_opt.as_ref().map(|t| t.is_standalone_server()).unwrap_or(false);
        if let Some(t) = tray_opt {
            t.ensure_proxy_zorder();
        }
        if hide && !standalone && !crate::tray::is_native_hide_suppressed() {
            hide_native_taskbars();
        }
        dock_bar_to_primary_monitor(hwnd);
        sync_secondary_bars();
        refresh_windows_and_repaint(hwnd);
        return LRESULT(0);
    }

    if shell_msg != 0 && msg == shell_msg {
        // HSHELL_FLASH = 0x8006
        if wparam.0 == 0x8006 {
            let target_hwnd = lparam.0;
            bar_lock().lock().flashing_hwnds.insert(target_hwnd);
            refresh_windows_and_repaint(hwnd);
        }
        return LRESULT(0);
    }

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            let mut renderer = bar_lock().lock().renderer.take();
            if let Some(r) = renderer.as_mut() {
                let _ = r.resize(w, h);
            }
            {
                let mut g = bar_lock().lock();
                g.recreate_retries = 0;
                g.renderer = renderer;
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            paint_bar();
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_APP_ICON_READY => {
            notify_flyout_icon_ready();
            invalidate_hwnd(hwnd);
            invalidate_all_secondary_bars();
            LRESULT(0)
        }
        WM_APP_WINDOWS_DIRTY => {
            clear_dirty_flag();
            refresh_windows_and_repaint(hwnd);
            LRESULT(0)
        }
        WM_APP_NATIVE_TRAY_SHOWN => {
            clear_native_tray_flag();
            let (hide_native, peeking, tray_opt) = {
                let g = bar_lock().lock();
                (
                    g.cfg.hide_native_taskbar,
                    is_peeking_native_locked(&g),
                    g.tray.clone(),
                )
            };
            let standalone = tray_opt.as_ref().map(|t| t.is_standalone_server()).unwrap_or(false);
            if let Some(t) = tray_opt {
                t.ensure_proxy_zorder();
            }
            if hide_native && !peeking && !standalone && !crate::tray::is_native_hide_suppressed() {
                ensure_native_taskbars_hidden();
            }
            LRESULT(0)
        }
        WM_APP_FULLSCREEN_CHECK => {
            clear_fullscreen_flag();
            check_fullscreen_state(hwnd);
            LRESULT(0)
        }
        WM_APP_TOGGLE_TASKVIEW => {
            refresh_windows_and_repaint(hwnd);
            let (bar_rc, scale, cfg, pal, items) = {
                let mut g = bar_lock().lock();
                g.last_taskview_hotkey_at = Some(Instant::now());
                (g.bar_rect, g.scale, g.cfg.clone(), g.palette, g.items.clone())
            };
            let ax = bar_rc.left + (bar_rc.right - bar_rc.left) / 2;
            toggle_flyout(
                FlyoutKind::TaskView,
                bar_rc,
                ax,
                cfg.position,
                scale,
                cfg,
                pal,
                items,
            );
            invalidate_hwnd(hwnd);
            LRESULT(0)
        }
        WM_APP_ALTTAB_STEP => {
            let delta = if wparam.0 == 0 { 1 } else { -1 };
            let (bar_rc, scale, cfg) = {
                let g = bar_lock().lock();
                (g.bar_rect, g.scale, g.cfg.clone())
            };
            alt_tab_step(delta, false, bar_rc, scale, cfg);
            LRESULT(0)
        }
        WM_APP_ALTTAB_NAV => {
            let (dx, dy) = match wparam.0 {
                1 => (-1, 0),
                2 => (1, 0),
                3 => (0, -1),
                4 => (0, 1),
                _ => (0, 0),
            };
            if dx != 0 || dy != 0 {
                alt_tab_nav(dx, dy);
            }
            LRESULT(0)
        }
        WM_APP_ALTTAB_COMMIT => {
            alt_tab_commit();
            invalidate_hwnd(hwnd);
            LRESULT(0)
        }
        WM_APP_ALTTAB_CANCEL => {
            alt_tab_cancel();
            invalidate_hwnd(hwnd);
            LRESULT(0)
        }
        WM_APP_SYS_UPDATED => {
            sync_bar_status_from_worker(hwnd);
            on_flyout_sys_updated();
            LRESULT(0)
        }
        WM_APP_SYNC_BAR_STATUS => {
            sync_bar_status_from_worker(hwnd);
            LRESULT(0)
        }
        WM_APP_TRAY_UPDATED => {
            refresh_promoted_tray_and_layout(hwnd, false);
            on_flyout_tray_updated();
            LRESULT(0)
        }
        WM_APP_NOTIFS_UPDATED => {
            let next_badge = notification_badge_status();
            let changed = {
                let g = bar_lock().lock();
                g.last_notif_badge != next_badge
            };
            if changed {
                invalidate_hwnd(hwnd);
            }
            on_flyout_notifs_updated();
            LRESULT(0)
        }
        WM_APP_FLYOUT_COMMAND => {
            handle_flyout_command(hwnd, wparam.0);
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED | WM_THEMECHANGED => {
            handle_flyout_command(hwnd, CMD_THEME_CHANGED);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            dock_bar_to_primary_monitor(hwnd);
            sync_secondary_bars();
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            if matches!(wparam.0, PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC) {
                reset_taskview_key_state();
                dock_bar_to_primary_monitor(hwnd);
                sync_secondary_bars();
                check_fullscreen_state(hwnd);
                refresh_windows_and_repaint(hwnd);
                let worker_opt = bar_lock().lock().worker.clone();
                if let Some(worker) = worker_opt {
                    worker.send(SysCmd::RefreshBarStatus);
                    worker.send(SysCmd::RefreshNotifications);
                }
            }
            LRESULT(1)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_CLOCK_STATUS => {
                    tick_background_focus_timer(hwnd);
                    let (fs_lowered, radio_active, use_24h, show_secs, last_t, last_d, last_badge, worker_opt) = {
                        let g = bar_lock().lock();
                        (
                            g.fullscreen_lowered,
                            g.radio.active_station.is_some(),
                            g.cfg.use_24h_clock,
                            g.cfg.show_clock_seconds,
                            g.last_clock_text.clone(),
                            g.last_date_text.clone(),
                            g.last_notif_badge,
                            g.worker.clone(),
                        )
                    };
                    if fs_lowered && !is_any_flyout_visible() {
                        // Pause bar repaints and WLAN/audio/SMTC polling during fullscreen games.
                        if radio_active {
                            if let Some(worker) = worker_opt {
                                worker.send(SysCmd::SyncRadioOnly);
                            }
                        }
                        return LRESULT(0);
                    }
                    let (t_str, d_str) = current_clock_strings(use_24h, show_secs);
                    let badge = notification_badge_status();
                    if t_str != last_t || d_str != last_d || badge != last_badge {
                        invalidate_hwnd(hwnd);
                        if t_str != last_t || d_str != last_d {
                            invalidate_all_secondary_bars();
                        }
                    }
                    if let Some(worker) = worker_opt {
                        worker.send(SysCmd::RefreshBarStatus);
                    }
                }
                TIMER_GUARDIAN => {
                    let (fs_lowered, fw, fs, tray_opt, refresh_coex, worker_opt) = {
                        let g = bar_lock().lock();
                        let rc = g.cfg.show_promoted_tray_icons
                            && g.cfg.tray_mode != TrayMode::NativeOverflow
                            && g.tray.as_ref().map(|t| !t.is_standalone_server()).unwrap_or(false);
                        (
                            g.fullscreen_lowered,
                            g.cfg.freeze_widgets,
                            g.cfg.freeze_shell_experience_host,
                            g.tray.clone(),
                            rc,
                            g.worker.clone(),
                        )
                    };
                    if fs_lowered && !is_any_flyout_visible() {
                        // Skip process scans, UIA tray refresh, and Z-order nudges while gaming.
                        return LRESULT(0);
                    }
                    // Self-heal if the taskbar drifted from its configured edge (e.g. after sleep/display reset).
                    if IsWindowVisible(hwnd).as_bool() {
                        let (expected_bar, mon_rc, pos, height_dip, scale) = {
                            let g = bar_lock().lock();
                            (g.bar_rect, g.monitor_rect, g.cfg.position, g.cfg.height_px, g.scale)
                        };
                        let mut actual = RECT::default();
                        let got = GetWindowRect(hwnd, &mut actual).is_ok();
                        let desired = if mon_rc.right > mon_rc.left && mon_rc.bottom > mon_rc.top {
                            let h_px = (height_dip as f32 * scale).round() as i32;
                            expected_bar_rect_for_monitor(mon_rc, pos, h_px)
                        } else {
                            expected_bar
                        };
                        if !got
                            || desired.bottom <= desired.top
                            || !rects_equal(actual, desired)
                            || !rects_equal(expected_bar, desired)
                        {
                            dock_bar_to_primary_monitor(hwnd);
                            sync_secondary_bars();
                        }
                    }
                    if let Some(worker) = worker_opt {
                        worker.send(SysCmd::RefreshNotifications);
                    }
                    if fw || fs {
                        std::thread::spawn(move || {
                            let _ = shell_guardian::enforce(fw, fs);
                        });
                    }
                    if refresh_coex {
                        if let Some(tm) = tray_opt {
                            tm.ensure_proxy_zorder();
                            tm.refresh_async();
                        }
                    }
                }
                TIMER_FULLSCREEN_CHECK => {
                    check_fullscreen_state(hwnd);
                }
                TIMER_TOOLTIP => {
                    show_pending_tooltip(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let (
                need_track,
                hover_changed,
                new_hit,
                drag_pin,
                start_x,
                prev_cursor_x,
                prev_drag_moved,
                prev_preview,
                pin_rects,
                pin_count,
            ) = {
                let mut g = bar_lock().lock();
                let nt = !g.tracking_mouse;
                if nt {
                    g.tracking_mouse = true;
                }
                let hit = g.layout.hit_test(x, y);
                let hc = g.hover != Some(hit);
                if hc {
                    g.hover = Some(hit);
                }
                let p_count = g.pins.len();
                let rects = g
                    .layout
                    .app_rects
                    .iter()
                    .take(p_count)
                    .copied()
                    .collect::<Vec<_>>();
                (
                    nt,
                    hc,
                    hit,
                    g.drag_pin_idx,
                    g.drag_start_x,
                    g.drag_cursor_x,
                    g.drag_moved,
                    g.drag_preview_idx,
                    rects,
                    p_count,
                )
            };
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }

            let mut drag_dirty = false;
            if drag_pin.is_some() {
                if (x - start_x).abs() > 8.0 && pin_count > 1 {
                    let drop_idx = compute_pin_drop_index(x, &pin_rects);
                    let mut g = bar_lock().lock();
                    let next_preview = Some(drop_idx.min(g.pins.len().saturating_sub(1)));
                    g.drag_moved = true;
                    g.drag_cursor_x = x;
                    g.drag_preview_idx = next_preview;
                    if !prev_drag_moved
                        || prev_preview != next_preview
                        || (x - prev_cursor_x).abs() > 0.5
                    {
                        drag_dirty = true;
                    }
                } else if prev_drag_moved && (x - prev_cursor_x).abs() > 0.5 {
                    bar_lock().lock().drag_cursor_x = x;
                    drag_dirty = true;
                }
                if drag_dirty {
                    cancel_and_hide_tooltip(hwnd);
                }
            } else if hover_changed {
                schedule_tooltip_for_hover(hwnd, new_hit);
            }

            if hover_changed || drag_dirty {
                invalidate_hwnd(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let changed = {
                let mut g = bar_lock().lock();
                g.tracking_mouse = false;
                g.hover.take().is_some()
            };
            cancel_and_hide_tooltip(hwnd);
            if changed {
                invalidate_hwnd(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            cancel_and_hide_tooltip(hwnd);
            let fg_raw = GetForegroundWindow().0 as isize;
            let (hit, start_drag, bar_rc, scale, cfg, pal, items, tray_opt, tray_entry) = {
                let mut g = bar_lock().lock();
                g.lbuttondown_fg_hwnd = fg_raw;
                let h = g.layout.hit_test(x, y);
                let mut sd = false;
                let mut te = None;
                match h {
                    BarHitTarget::AppItem(idx) if idx < g.pins.len() => {
                        g.drag_pin_idx = Some(idx);
                        g.drag_start_x = x;
                        g.drag_cursor_x = x;
                        g.drag_moved = false;
                        g.drag_preview_idx = Some(idx);
                        sd = true;
                    }
                    BarHitTarget::TrayIcon(idx) => {
                        te = g.promoted_tray.get(idx).cloned();
                    }
                    _ => {}
                }
                (
                    h,
                    sd,
                    g.bar_rect,
                    g.scale,
                    g.cfg.clone(),
                    g.palette,
                    g.items.clone(),
                    g.tray.clone(),
                    te,
                )
            };
            if start_drag {
                SetCapture(hwnd);
            }
            match hit {
                BarHitTarget::Start => {
                    hide_flyout();
                    toggle_quicksearch_start(&cfg);
                }
                BarHitTarget::TaskView => {
                    let ax = bar_rc.left + (bar_rc.right - bar_rc.left) / 2;
                    toggle_flyout(
                        FlyoutKind::TaskView,
                        bar_rc,
                        ax,
                        cfg.position,
                        scale,
                        cfg,
                        pal,
                        items,
                    );
                }
                BarHitTarget::MediaPrev => {
                    if !is_flyout_visible_kind(&FlyoutKind::Media) {
                        hide_flyout();
                    }
                    let (is_radio, worker_opt) = {
                        let g = bar_lock().lock();
                        (
                            effective_media_status(&g.media, &g.radio).1,
                            g.worker.clone(),
                        )
                    };
                    if let Some(worker) = worker_opt {
                        worker.send(if is_radio {
                            SysCmd::RadioPrevStation
                        } else {
                            SysCmd::MediaPrev
                        });
                    }
                }
                BarHitTarget::MediaPlayPause => {
                    if !is_flyout_visible_kind(&FlyoutKind::Media) {
                        hide_flyout();
                    }
                    let (is_radio, worker_opt) = {
                        let mut g = bar_lock().lock();
                        let (eff, is_r) = effective_media_status(&g.media, &g.radio);
                        if is_r {
                            let next = !(g.radio.is_playing
                                || g.radio.is_buffering
                                || g.radio.is_reconnecting);
                            g.radio.is_playing = next;
                            g.radio.is_buffering = next;
                            g.radio.is_reconnecting = false;
                        } else if eff.active {
                            g.media.is_playing = !g.media.is_playing;
                        }
                        (is_r, g.worker.clone())
                    };
                    invalidate_hwnd(hwnd);
                    if let Some(worker) = worker_opt {
                        worker.send(if is_radio {
                            SysCmd::RadioTogglePlayPause
                        } else {
                            SysCmd::MediaPlayPause
                        });
                    }
                }
                BarHitTarget::MediaNext => {
                    if !is_flyout_visible_kind(&FlyoutKind::Media) {
                        hide_flyout();
                    }
                    let (is_radio, worker_opt) = {
                        let g = bar_lock().lock();
                        (
                            effective_media_status(&g.media, &g.radio).1,
                            g.worker.clone(),
                        )
                    };
                    if let Some(worker) = worker_opt {
                        worker.send(if is_radio {
                            SysCmd::RadioNextStation
                        } else {
                            SysCmd::MediaNext
                        });
                    }
                }
                BarHitTarget::MediaBody => {
                    let ax = {
                        let g = bar_lock().lock();
                        g.layout
                            .media_rect
                            .map(|r| bar_rc.left + (r.x + r.w * 0.5).round() as i32)
                            .unwrap_or(bar_rc.left + x.round() as i32)
                    };
                    toggle_flyout(
                        FlyoutKind::Media,
                        bar_rc,
                        ax,
                        cfg.position,
                        scale,
                        cfg,
                        pal,
                        items,
                    );
                }
                BarHitTarget::TrayChevron => {
                    if cfg.tray_mode == TrayMode::NativeOverflow {
                        hide_flyout();
                        bar_lock().lock().native_peek_until = Some(
                            Instant::now() + Duration::from_millis(NATIVE_PEEK_SUPPRESS_MS),
                        );
                        TrayManager::open_native_tray_overflow_clean(
                            hwnd,
                            bar_rc,
                            cfg.hide_native_taskbar,
                        );
                    } else {
                        let ax = bar_rc.left + x.round() as i32;
                        toggle_flyout(
                            FlyoutKind::TrayOverflow,
                            bar_rc,
                            ax,
                            cfg.position,
                            scale,
                            cfg,
                            pal,
                            items,
                        );
                    }
                }
                BarHitTarget::TrayIcon(_) => {
                    hide_flyout();
                    if let (Some(tm), Some(entry)) = (tray_opt, tray_entry) {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        let _ = tm.dispatch_click(hwnd, &entry, TrayClickKind::Left, pt);
                    }
                }
                BarHitTarget::KeyboardLayout => {
                    let ax = bar_rc.left + x.round() as i32;
                    toggle_flyout(
                        FlyoutKind::KeyboardLayouts,
                        bar_rc,
                        ax,
                        cfg.position,
                        scale,
                        cfg,
                        pal,
                        items,
                    );
                }
                BarHitTarget::QuickSettings => {
                    let ax = bar_rc.left + x.round() as i32;
                    toggle_flyout(
                        FlyoutKind::QuickSettings,
                        bar_rc,
                        ax,
                        cfg.position,
                        scale,
                        cfg,
                        pal,
                        items,
                    );
                }
                BarHitTarget::Clock => {
                    let ax = bar_rc.left + x.round() as i32;
                    toggle_flyout(
                        FlyoutKind::Calendar,
                        bar_rc,
                        ax,
                        cfg.position,
                        scale,
                        cfg,
                        pal,
                        items,
                    );
                }
                BarHitTarget::EmptyBar | BarHitTarget::ShowDesktop => {
                    hide_flyout();
                }
                _ => {}
            }
            invalidate_hwnd(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let (tray_opt, tray_entry) = {
                let g = bar_lock().lock();
                if let BarHitTarget::TrayIcon(idx) = g.layout.hit_test(x, y) {
                    (g.tray.clone(), g.promoted_tray.get(idx).cloned())
                } else {
                    (None, None)
                }
            };
            if let (Some(tm), Some(entry)) = (tray_opt, tray_entry) {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = tm.dispatch_click(hwnd, &entry, TrayClickKind::DoubleLeft, pt);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let (
                was_drag_moved,
                drag_src,
                pins_to_save,
                down_fg,
                hit,
                bar_rc,
                scale,
                cfg,
                pal,
                items,
                mut sd_active,
                wins,
            ) = {
                let mut g = bar_lock().lock();
                let dm = g.drag_moved;
                let ds = g.drag_pin_idx.take();
                let dd = g.drag_preview_idx.take();
                let dfg = g.lbuttondown_fg_hwnd;
                g.lbuttondown_fg_hwnd = 0;
                g.drag_moved = false;
                g.drag_cursor_x = 0.0;
                let mut saved_pins = None;
                if dm {
                    if let (Some(src), Some(dst)) = (ds, dd) {
                        if src < g.pins.len() && dst < g.pins.len() && src != dst {
                            let pin = g.pins.remove(src);
                            g.pins.insert(dst, pin);
                            recompute_items_and_layout(&mut g);
                            saved_pins = Some(g.pins.clone());
                        }
                    }
                }
                let h = g.layout.hit_test(x, y);
                (
                    dm,
                    ds,
                    saved_pins,
                    dfg,
                    h,
                    g.bar_rect,
                    g.scale,
                    g.cfg.clone(),
                    g.palette,
                    g.items.clone(),
                    g.show_desktop_active,
                    g.windows.clone(),
                )
            };
            if drag_src.is_some() {
                let _ = ReleaseCapture();
            }
            if let Some(pins) = pins_to_save {
                save_pinned(&pins);
                update_secondary_bars_windows(&pins, &items, &cfg);
            }
            if was_drag_moved {
                invalidate_hwnd(hwnd);
                return LRESULT(0);
            }

            match hit {
                BarHitTarget::AppItem(idx) => {
                    if let Some(item) = items.get(idx) {
                        if item.windows.is_empty() {
                            hide_flyout();
                            if let Some(pin) = &item.pinned {
                                launch_app(&pin.target, &pin.args, &cfg);
                            }
                        } else if item.windows.len() == 1 {
                            hide_flyout();
                            let wh = item.windows[0].hwnd;
                            let was_active = (wh == down_fg) || item.windows[0].is_active;
                            bar_lock().lock().flashing_hwnds.remove(&wh);
                            activate_or_toggle_window(wh, true, was_active);
                            refresh_windows_and_repaint(hwnd);
                        } else {
                            let ax = bar_lock()
                                .lock()
                                .layout
                                .app_rects
                                .get(idx)
                                .map(|r| bar_rc.left + (r.x + r.w * 0.5).round() as i32)
                                .unwrap_or(bar_rc.left + x.round() as i32);
                            toggle_flyout(
                                FlyoutKind::WindowGroup {
                                    item_key: item.key.clone(),
                                },
                                bar_rc,
                                ax,
                                cfg.position,
                                scale,
                                cfg,
                                pal,
                                items,
                            );
                        }
                    }
                }
                BarHitTarget::ShowDesktop => {
                    hide_flyout();
                    toggle_show_desktop(&wins, &mut sd_active);
                    bar_lock().lock().show_desktop_active = sd_active;
                }
                BarHitTarget::EmptyBar => {
                    hide_flyout();
                }
                _ => {}
            }
            invalidate_hwnd(hwnd);
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            cancel_and_hide_tooltip(hwnd);
            let (hit, cfg, items, tray_opt, tray_entry) = {
                let g = bar_lock().lock();
                let h = g.layout.hit_test(x, y);
                let te = match h {
                    BarHitTarget::TrayIcon(idx) => g.promoted_tray.get(idx).cloned(),
                    _ => None,
                };
                (h, g.cfg.clone(), g.items.clone(), g.tray.clone(), te)
            };
            match hit {
                BarHitTarget::AppItem(idx) => {
                    if let Some(item) = items.get(idx) {
                        if let Some(pin) = &item.pinned {
                            launch_app(&pin.target, &pin.args, &cfg);
                        } else if let Some(w) = item.windows.first() {
                            launch_app(&w.exe_path, "", &cfg);
                        }
                    }
                }
                BarHitTarget::TrayIcon(_) => {
                    if let (Some(tm), Some(entry)) = (tray_opt, tray_entry) {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        let _ = tm.dispatch_click(hwnd, &entry, TrayClickKind::Middle, pt);
                    }
                }
                BarHitTarget::QuickSettings => {
                    handle_quick_settings_toggle_mute(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) as i16) as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let hit = bar_lock().lock().layout.hit_test(pt.x as f32, pt.y as f32);
            if matches!(hit, BarHitTarget::QuickSettings) {
                handle_quick_settings_volume_delta(hwnd, delta * 0.04);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            cancel_and_hide_tooltip(hwnd);
            let (hit, pos, tray_opt, tray_entry) = {
                let g = bar_lock().lock();
                let h = g.layout.hit_test(x, y);
                let te = match h {
                    BarHitTarget::TrayIcon(idx) => g.promoted_tray.get(idx).cloned(),
                    _ => None,
                };
                (h, g.cfg.position, g.tray.clone(), te)
            };
            hide_flyout();
            match hit {
                BarHitTarget::Start => show_winx_menu(hwnd, pos),
                BarHitTarget::AppItem(idx) => show_app_context_menu(hwnd, idx),
                BarHitTarget::TrayIcon(_) => {
                    if let (Some(tm), Some(entry)) = (tray_opt, tray_entry) {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        let shift_held =
                            windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0;
                        if shift_held {
                            show_tray_icon_context_menu(hwnd, entry, pt);
                        } else if let TrayClickOutcome::ShowContextMenu(menu_entry) =
                            tm.dispatch_click(hwnd, &entry, TrayClickKind::Right, pt)
                        {
                            show_tray_icon_context_menu(hwnd, menu_entry, pt);
                        }
                    }
                }
                _ => show_bar_context_menu(hwnd),
            }
            LRESULT(0)
        }
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                let tray_opt = bar_lock().lock().tray.clone();
                if let Some(t) = tray_opt {
                    t.shutdown();
                }
                sys_info::restore_night_light_if_active();
                shell_guardian::resume_all();
                ensure_native_taskbars_restored();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            uninstall_taskview_kb_hook();
            TB_BAR_HWND_RAW.store(0, Ordering::Release);
            let _ = KillTimer(hwnd, TIMER_CLOCK_STATUS);
            let _ = KillTimer(hwnd, TIMER_GUARDIAN);
            let _ = KillTimer(hwnd, TIMER_FULLSCREEN_CHECK);
            let _ = KillTimer(hwnd, TIMER_TOOLTIP);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
