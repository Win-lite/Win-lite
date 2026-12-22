use crate::d2d::{Align, D2dRenderer, FontKind};
use crate::sys_info;
use crate::sys_worker::{SysCmd, SysWorkerHandle};
use crate::tray::{TrayClickKind, TrayClickOutcome, TrayManager};
use crate::win_util::{
    apply_acrylic_backdrop, apply_pill_window_region, broadcast_winlite_theme_changed,
    force_foreground, load_embedded_app_icon, module_handle, shell_open, to_wide,
    toggle_windows_theme_mode, trim_working_set, AsyncIconStore,
};
use crate::window_tracker;
use parking_lot::Mutex;
use rust_taskbar::anim::FlyoutAnimState;
use rust_taskbar::calendar::{
    build_month_grid, day_of_week, month_name, next_month, prev_month, weekday_name,
    FocusTimerState,
};
use rust_taskbar::config::{load_tray_prefs, save_tray_prefs, Config, TaskbarPosition, TrayPrefs};
use rust_taskbar::layout::RectF;
use rust_taskbar::model::{
    battery_summary, bt_device_glyph, effective_media_status, filter_wifi_networks_for_tab,
    friendly_app_name, volume_glyph, wifi_glyph, AppAudioSession, BatteryStatus,
    BluetoothDeviceEntry, DisplayTopology, KeyboardLayoutInfo, NotificationEntry,
    NotificationSource, PowerMode, SystemStatusSnapshot, TaskbarItem, TrayAppEntry,
    VirtualDesktopSnapshot, WifiNetworkEntry, WindowEntry, LOFI_STATIONS,
};
use rust_taskbar::theme::{
    load_shared_theme_preset, save_shared_theme_preset, Rgba, TaskbarPalette, ThemeMode,
    ThemePreset,
};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use win_lite_core::popup_menu::{show_popup_menu, MenuAlign, MenuItem};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
    DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromRect, ScreenToClient, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, KillTimer, LoadCursorW, PostMessageW,
    RegisterClassW, SetTimer, SetWindowPos, SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx,
    CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, HHOOK, HWND_TOPMOST, IDC_ARROW, MSLLHOOKSTRUCT,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, WA_INACTIVE, WH_MOUSE_LL,
    WM_ACTIVATE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WM_SIZE, WM_TIMER, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_MBUTTONDOWN: u32 = 0x0207;

const TIMER_FLYOUT_TICK: usize = 201;
const TIMER_OSD_HIDE: usize = 202;
const TIMER_ANIM: usize = 203;
const TIMER_IDLE_TRIM: usize = 204;
const TIMER_TRAY_MENU_WATCH: usize = 205;
const TIMER_TASKVIEW_REFRESH: usize = 206;

const TOGGLE_DEBOUNCE: Duration = Duration::from_millis(220);
const IDLE_TRIM_DELAY_MS: u32 = 15_000;
const ANIM_FRAME_MS: u32 = 16;

const CAL_WIDTH_DIP: f32 = 356.0;
const CAL_NOTIF_H_DIP: f32 = 236.0;
const CAL_GAP_DIP: f32 = 10.0;
const CAL_CARD_EXPANDED_DIP: f32 = 382.0;
const CAL_CARD_COLLAPSED_DIP: f32 = 52.0;

pub const WM_APP_FLYOUT_COMMAND: u32 = 0x8000 + 40;
const WM_APP_FLYOUT_HIDE: u32 = 0x8000 + 41;

static FLYOUT_HWND_RAW: AtomicIsize = AtomicIsize::new(0);
static FLYOUT_VISIBLE: AtomicBool = AtomicBool::new(false);
static FLYOUT_IN_MENU: AtomicBool = AtomicBool::new(false);
static FLYOUT_OPEN_GEN: AtomicU64 = AtomicU64::new(0);
static FLYOUT_RECT_L: AtomicI32 = AtomicI32::new(0);
static FLYOUT_RECT_T: AtomicI32 = AtomicI32::new(0);
static FLYOUT_RECT_R: AtomicI32 = AtomicI32::new(0);
static FLYOUT_RECT_B: AtomicI32 = AtomicI32::new(0);
static FLYOUT_BAR_L: AtomicI32 = AtomicI32::new(0);
static FLYOUT_BAR_T: AtomicI32 = AtomicI32::new(0);
static FLYOUT_BAR_R: AtomicI32 = AtomicI32::new(0);
static FLYOUT_BAR_B: AtomicI32 = AtomicI32::new(0);
static FLYOUT_MOUSE_HOOK_RAW: AtomicIsize = AtomicIsize::new(0);

#[inline]
fn update_cached_flyout_rect(x: i32, y: i32, w: i32, h: i32) {
    FLYOUT_RECT_L.store(x, Ordering::Release);
    FLYOUT_RECT_T.store(y, Ordering::Release);
    FLYOUT_RECT_R.store(x.saturating_add(w), Ordering::Release);
    FLYOUT_RECT_B.store(y.saturating_add(h), Ordering::Release);
}

#[inline]
fn update_cached_bar_rect(rc: RECT) {
    FLYOUT_BAR_L.store(rc.left, Ordering::Release);
    FLYOUT_BAR_T.store(rc.top, Ordering::Release);
    FLYOUT_BAR_R.store(rc.right, Ordering::Release);
    FLYOUT_BAR_B.store(rc.bottom, Ordering::Release);
}

#[inline]
fn set_flyout_in_menu(in_menu: bool) {
    FLYOUT_IN_MENU.store(in_menu, Ordering::Release);
}

#[inline]
fn point_in_rect_atomics(
    pt: POINT,
    l: &AtomicI32,
    t: &AtomicI32,
    r: &AtomicI32,
    b: &AtomicI32,
) -> bool {
    let left = l.load(Ordering::Acquire);
    let top = t.load(Ordering::Acquire);
    let right = r.load(Ordering::Acquire);
    let bottom = b.load(Ordering::Acquire);
    pt.x >= left && pt.x < right && pt.y >= top && pt.y < bottom
}

fn install_flyout_mouse_hook() {
    if FLYOUT_MOUSE_HOOK_RAW.load(Ordering::Acquire) != 0 {
        return;
    }
    unsafe {
        let hinst = module_handle();
        if let Ok(hhook) = SetWindowsHookExW(WH_MOUSE_LL, Some(flyout_ll_mouse_proc), hinst, 0) {
            let raw = hhook.0 as isize;
            if raw != 0 {
                if FLYOUT_MOUSE_HOOK_RAW
                    .compare_exchange(0, raw, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    let _ = UnhookWindowsHookEx(hhook);
                }
            }
        }
    }
}

fn uninstall_flyout_mouse_hook() {
    let raw = FLYOUT_MOUSE_HOOK_RAW.swap(0, Ordering::AcqRel);
    if raw != 0 {
        unsafe {
            let _ = UnhookWindowsHookEx(HHOOK(raw as *mut _));
        }
    }
}

unsafe extern "system" fn flyout_ll_mouse_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        let msg = wparam.0 as u32;
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN)
            && FLYOUT_VISIBLE.load(Ordering::Acquire)
            && !FLYOUT_IN_MENU.load(Ordering::Acquire)
        {
            let ms = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            let in_flyout = point_in_rect_atomics(
                ms.pt,
                &FLYOUT_RECT_L,
                &FLYOUT_RECT_T,
                &FLYOUT_RECT_R,
                &FLYOUT_RECT_B,
            );
            let in_bar = point_in_rect_atomics(
                ms.pt,
                &FLYOUT_BAR_L,
                &FLYOUT_BAR_T,
                &FLYOUT_BAR_R,
                &FLYOUT_BAR_B,
            );
            if !in_flyout && !in_bar {
                let hwnd_raw = FLYOUT_HWND_RAW.load(Ordering::Acquire);
                let gen = FLYOUT_OPEN_GEN.load(Ordering::Acquire);
                if hwnd_raw != 0 {
                    let _ = PostMessageW(
                        HWND(hwnd_raw as *mut _),
                        WM_APP_FLYOUT_HIDE,
                        WPARAM(gen as usize),
                        LPARAM(0),
                    );
                }
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}
pub const CMD_RELOAD_PINS: usize = 1;
pub const CMD_RESTORE_AND_EXIT: usize = 2;
pub const CMD_TOGGLE_ALIGNMENT: usize = 3;
pub const CMD_OPEN_CONFIG: usize = 4;
pub const CMD_REFRESH_WINDOWS: usize = 5;
pub const CMD_THEME_CHANGED: usize = 6;
pub const CMD_PEEK_NATIVE_TRAY: usize = 7;
pub const CMD_TRAY_PREFS_CHANGED: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuickSettingsPage {
    Main,
    Wifi,
    Bluetooth,
    Themes,
    Project,
    Audio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WifiTab {
    Available,
    Saved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlyoutKind {
    QuickSettings,
    Calendar,
    Media,
    TaskView,
    AltTab,
    WindowGroup { item_key: String },
    KeyboardLayouts,
    TrayOverflow,
}

#[derive(Debug, Clone)]
enum FlyoutAction {
    QsBackMain,
    ToggleWifiRadio,
    OpenWifiPage,
    SelectWifiTab(WifiTab),
    RefreshWifiNetworks,
    OpenLocationSettings,
    OpenWifiSettings,
    ConnectWifi(String),
    DisconnectWifi,
    ToggleBluetoothRadio,
    OpenBluetoothPage,
    RefreshBluetoothDevices,
    ToggleBluetoothDevice {
        address: u64,
        connect: bool,
    },
    OpenBluetoothSettings,
    ToggleAirplaneInPlace,
    CyclePowerMode,
    ToggleNightLight,
    ToggleTheme,
    ToggleHotspotInPlace,
    OpenThemesPage,
    SelectThemePreset(ThemePreset),
    OpenProjectPage,
    ApplyDisplayTopology(DisplayTopology),
    OpenAudioPage,
    ToggleAppSessionMute(u32),
    AppSessionSlider(u32),
    OpenSettingsApp,
    ToggleMute,
    VolumeSlider,
    BrightnessSlider,
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    MediaFocusApp,
    RadioSelectStation(usize),
    RadioStop,
    RadioVolumeSlider,
    ToggleDnd,
    ClearNotifications,
    DismissNotification { id: u64, winrt_id: Option<u32> },
    FocusNotificationApp(String),
    CalToggleCollapse,
    CalPrevMonth,
    CalNextMonth,
    CalToday,
    FocusStepMins(i32),
    FocusToggle,
    FocusReset,
    FocusWindow(isize),
    CloseWindow(isize),
    DesktopPrev,
    DesktopNext,
    DesktopNew,
    DesktopSwitch(usize),
    DesktopClose(usize),
    MoveWindowNextDesktop {
        hwnd: isize,
        current_desktop_idx: usize,
    },
    LaunchGroupNew(String),
    SelectKeyboard(isize),
    ActivateTrayApp(TrayAppEntry),
}

struct HitZone {
    rect: RectF,
    action: FlyoutAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragSlider {
    None,
    Volume,
    Brightness,
    RadioVolume,
    AppSession(u32),
}

struct FlyoutState {
    hwnd: HWND,
    bar_hwnd: HWND,
    worker: Option<Arc<SysWorkerHandle>>,
    tray: Option<Arc<TrayManager>>,
    visible: bool,
    in_context_menu: bool,
    tray_menu_owner_pid: Option<u32>,
    tray_menu_started: Option<Instant>,
    kind: FlyoutKind,
    qs_page: QuickSettingsPage,
    active_preset: ThemePreset,
    palette: TaskbarPalette,
    scale: f32,
    width: f32,
    height: f32,
    anchor_bar_rect: RECT,
    position: TaskbarPosition,
    target_x: i32,
    target_y: i32,
    last_applied_y: i32,
    last_hide_at: Option<Instant>,
    last_hidden_kind: Option<FlyoutKind>,
    cfg: Config,
    tray_prefs: TrayPrefs,
    snapshot: SystemStatusSnapshot,
    wifi_networks: Vec<WifiNetworkEntry>,
    wifi_location_blocked: bool,
    wifi_tab: WifiTab,
    bluetooth_devices: Vec<BluetoothDeviceEntry>,
    audio_sessions: Vec<AppAudioSession>,
    notifications: Vec<NotificationEntry>,
    dnd_enabled: bool,
    loading_wifi: bool,
    loading_bluetooth: bool,
    busy_bt_address: Option<u64>,
    loading_audio: bool,
    app_slider_rects: Vec<(u32, RectF)>,
    items: Vec<TaskbarItem>,
    vd_snapshot: VirtualDesktopSnapshot,
    tv_windows: Vec<WindowEntry>,
    tv_selected_desktop: usize,
    alt_tab_windows: Vec<WindowEntry>,
    alt_tab_selected: usize,
    alt_tab_cols: usize,
    alt_tab_via_touchpad: bool,
    layouts: Vec<KeyboardLayoutInfo>,
    tray_apps: Vec<TrayAppEntry>,
    tray_icon_rects: Vec<(RectF, TrayAppEntry)>,
    cal_year: i32,
    cal_month: u32,
    calendar_collapsed: bool,
    cal_hover_cell: Option<usize>,
    cal_cell_rects: Vec<RectF>,
    cal_grid_rect: RectF,
    focus_timer: FocusTimerState,
    last_badge_status: (usize, bool),
    hover_idx: Option<usize>,
    hover_slider: DragSlider,
    dragging: DragSlider,
    vol_slider_rect: RectF,
    bright_slider_rect: RectF,
    radio_slider_rect: RectF,
    scroll_viewport: RectF,
    scroll_content_h: f32,
    scroll_max: f32,
    zones: Vec<HitZone>,
    anim: FlyoutAnimState,
    last_anim_tick: Option<Instant>,
    tiles_animating: bool,
    recreate_retry_pending: bool,
    renderer: Option<D2dRenderer>,
    icons: Option<Arc<AsyncIconStore>>,
    tracking_mouse: bool,
}

unsafe impl Send for FlyoutState {}

static FLYOUT_STATE: OnceLock<Mutex<FlyoutState>> = OnceLock::new();

fn flyout_lock() -> &'static Mutex<FlyoutState> {
    FLYOUT_STATE.get_or_init(|| {
        let lt = unsafe { GetLocalTime() };
        let mut anim = FlyoutAnimState::default();
        anim.calendar_expand.snap_to(1.0);
        anim.open_progress.snap_to(1.0);
        Mutex::new(FlyoutState {
            hwnd: HWND::default(),
            bar_hwnd: HWND::default(),
            worker: None,
            tray: None,
            visible: false,
            in_context_menu: false,
            tray_menu_owner_pid: None,
            tray_menu_started: None,
            kind: FlyoutKind::QuickSettings,
            qs_page: QuickSettingsPage::Main,
            active_preset: ThemePreset::AdaptiveLiquidGlass,
            palette: TaskbarPalette::for_mode(
                ThemeMode::Dark,
                rust_taskbar::theme::DEFAULT_ACCENT_RGB,
            ),
            scale: 1.0,
            width: 360.0,
            height: 360.0,
            anchor_bar_rect: RECT::default(),
            position: TaskbarPosition::Bottom,
            target_x: 0,
            target_y: 0,
            last_applied_y: 0,
            last_hide_at: None,
            last_hidden_kind: None,
            cfg: Config::default(),
            tray_prefs: TrayPrefs::default(),
            snapshot: SystemStatusSnapshot::default(),
            wifi_networks: Vec::new(),
            wifi_location_blocked: false,
            wifi_tab: WifiTab::Available,
            bluetooth_devices: Vec::new(),
            audio_sessions: Vec::new(),
            notifications: Vec::new(),
            dnd_enabled: false,
            loading_wifi: false,
            loading_bluetooth: false,
            busy_bt_address: None,
            loading_audio: false,
            app_slider_rects: Vec::new(),
            items: Vec::new(),
            vd_snapshot: VirtualDesktopSnapshot::default(),
            tv_windows: Vec::new(),
            tv_selected_desktop: 0,
            alt_tab_windows: Vec::new(),
            alt_tab_selected: 0,
            alt_tab_cols: 1,
            alt_tab_via_touchpad: false,
            layouts: Vec::new(),
            tray_apps: Vec::new(),
            tray_icon_rects: Vec::new(),
            cal_year: lt.wYear as i32,
            cal_month: lt.wMonth as u32,
            calendar_collapsed: false,
            cal_hover_cell: None,
            cal_cell_rects: Vec::new(),
            cal_grid_rect: RectF::default(),
            focus_timer: FocusTimerState::default(),
            last_badge_status: (0, false),
            hover_idx: None,
            hover_slider: DragSlider::None,
            dragging: DragSlider::None,
            vol_slider_rect: RectF::default(),
            bright_slider_rect: RectF::default(),
            radio_slider_rect: RectF::default(),
            scroll_viewport: RectF::default(),
            scroll_content_h: 0.0,
            scroll_max: 0.0,
            zones: Vec::new(),
            anim,
            last_anim_tick: None,
            tiles_animating: false,
            recreate_retry_pending: false,
            renderer: None,
            icons: None,
            tracking_mouse: false,
        })
    })
}

#[inline]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

#[inline]
fn lerp_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

fn fade_palette(p: &TaskbarPalette, alpha: f32) -> TaskbarPalette {
    let a = alpha.clamp(0.0, 1.0);
    if a >= 0.999 {
        return *p;
    }
    let sc = |c: Rgba| c.with_alpha(c.a * a);
    TaskbarPalette {
        bar_tint: sc(p.bar_tint),
        bar_hairline: sc(p.bar_hairline),
        hover_tile: sc(p.hover_tile),
        active_tile: sc(p.active_tile),
        active_tile_border: sc(p.active_tile_border),
        pill_active: sc(p.pill_active),
        pill_inactive: sc(p.pill_inactive),
        pill_flash: sc(p.pill_flash),
        text: sc(p.text),
        muted: sc(p.muted),
        accent: sc(p.accent),
        accent_deep: sc(p.accent_deep),
        accent_text: sc(p.accent_text),
        flyout_bg: sc(p.flyout_bg),
        flyout_card: sc(p.flyout_card),
        flyout_card_hover: sc(p.flyout_card_hover),
        flyout_border: sc(p.flyout_border),
        slider_track: sc(p.slider_track),
        danger: sc(p.danger),
        bar_top: sc(p.bar_top),
        bar_bot: sc(p.bar_bot),
        flyout_top: sc(p.flyout_top),
        flyout_bot: sc(p.flyout_bot),
        card_top: sc(p.card_top),
        card_bot: sc(p.card_bot),
        selected_top: sc(p.selected_top),
        selected_bot: sc(p.selected_bot),
        sheen_top: sc(p.sheen_top),
        rim_top: sc(p.rim_top),
        rim_mid: sc(p.rim_mid),
        rim_bot: sc(p.rim_bot),
        ..*p
    }
}

fn intersect_rect(a: RectF, b: RectF) -> Option<RectF> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    if x1 > x0 && y1 > y0 {
        Some(RectF::new(x0, y0, x1 - x0, y1 - y0))
    } else {
        None
    }
}

fn calendar_height_dip(expand: f32) -> f32 {
    let cal_h = lerp_f32(CAL_CARD_COLLAPSED_DIP, CAL_CARD_EXPANDED_DIP, expand);
    CAL_NOTIF_H_DIP + CAL_GAP_DIP + cal_h
}

fn compute_flyout_y(anchor_bar_rect: RECT, position: TaskbarPosition, h_px: i32, s: f32) -> i32 {
    let gap = (8.0 * s).round() as i32;
    match position {
        TaskbarPosition::Bottom => anchor_bar_rect.top - h_px - gap,
        TaskbarPosition::Top => anchor_bar_rect.bottom + gap,
    }
}

fn start_anim_timer(hwnd: HWND) {
    if !hwnd.0.is_null() {
        unsafe {
            let _ = SetTimer(hwnd, TIMER_ANIM, ANIM_FRAME_MS, None);
        }
    }
}

fn stop_anim_timer(hwnd: HWND) {
    if !hwnd.0.is_null() {
        unsafe {
            let _ = KillTimer(hwnd, TIMER_ANIM);
        }
    }
}

fn invalidate_flyout(hwnd: HWND) {
    if !hwnd.0.is_null() {
        unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

fn push_clipped_zone(zones: &mut Vec<HitZone>, viewport: RectF, rect: RectF, action: FlyoutAction) {
    if let Some(clipped) = intersect_rect(rect, viewport) {
        zones.push(HitZone {
            rect: clipped,
            action,
        });
    }
}

fn resize_flyout_renderer(w_px: u32, h_px: u32) {
    let opt_r = flyout_lock().lock().renderer.take();
    if let Some(mut r) = opt_r {
        let _ = r.resize(w_px.max(1), h_px.max(1));
        let mut g = flyout_lock().lock();
        if g.renderer.is_none() {
            g.renderer = Some(r);
        }
    }
}

fn release_flyout_renderer_if_hidden() -> bool {
    let opt_r = {
        let mut g = flyout_lock().lock();
        if !g.visible {
            g.renderer.take()
        } else {
            None
        }
    };
    if let Some(mut r) = opt_r {
        r.release_target();
        let mut g = flyout_lock().lock();
        if g.renderer.is_none() {
            g.renderer = Some(r);
        }
        true
    } else {
        false
    }
}

fn resize_osd_renderer(w_px: u32, h_px: u32) {
    let opt_r = osd_lock().lock().renderer.take();
    if let Some(mut r) = opt_r {
        let _ = r.resize(w_px.max(1), h_px.max(1));
        let mut g = osd_lock().lock();
        if g.renderer.is_none() {
            g.renderer = Some(r);
        }
    }
}

fn release_osd_renderer() {
    let opt_r = osd_lock().lock().renderer.take();
    if let Some(mut r) = opt_r {
        r.release_target();
        let mut g = osd_lock().lock();
        if g.renderer.is_none() {
            g.renderer = Some(r);
        }
    }
}

fn draw_scrollbar(
    renderer: &D2dRenderer,
    viewport: RectF,
    content_h: f32,
    scroll_y: f32,
    pal: &TaskbarPalette,
    s: f32,
) {
    if content_h <= viewport.h + 1.0 || viewport.h <= 12.0 {
        return;
    }
    let bar_w = (3.5 * s).max(2.5);
    let track_pad = (2.0 * s).max(1.5);
    let track_h = (viewport.h - track_pad * 2.0).max(8.0);
    let ratio = (viewport.h / content_h).clamp(0.12, 1.0);
    let thumb_h = (track_h * ratio).max(20.0 * s).min(track_h);
    let max_scroll = (content_h - viewport.h).max(1.0);
    let frac = (scroll_y / max_scroll).clamp(0.0, 1.0);
    let tx = viewport.x + viewport.w - bar_w - (1.5 * s);
    let ty = viewport.y + track_pad + (track_h - thumb_h) * frac;
    renderer.fill_rounded_rect(
        RectF::new(tx, ty, bar_w, thumb_h),
        bar_w * 0.5,
        pal.muted.with_alpha(pal.muted.a * 0.42),
    );
}

fn qs_height_dip(page: QuickSettingsPage, has_brightness: bool) -> f32 {
    match page {
        QuickSettingsPage::Main => {
            if has_brightness {
                436.0
            } else {
                392.0
            }
        }
        QuickSettingsPage::Wifi
        | QuickSettingsPage::Bluetooth
        | QuickSettingsPage::Themes
        | QuickSettingsPage::Project
        | QuickSettingsPage::Audio => 436.0,
    }
}

pub fn create_flyout_window(
    bar_hwnd: HWND,
    icons: Arc<AsyncIconStore>,
    palette: TaskbarPalette,
    worker: Arc<SysWorkerHandle>,
    tray: Arc<TrayManager>,
) -> HWND {
    let class_w = to_wide("RustTaskbarFlyoutClass");
    let title_w = to_wide("RustTaskbarFlyout");
    unsafe {
        let hinst = module_handle();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(flyout_wnd_proc),
            hInstance: hinst.into(),
            hIcon: load_embedded_app_icon(32),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            0,
            0,
            360,
            360,
            None,
            None,
            hinst,
            None,
        )
        .unwrap_or_default();

        apply_acrylic_backdrop(
            hwnd,
            palette.mode,
            palette.backdrop,
            true,
            palette.dwm_border_colorref,
        );

        worker.set_flyout_hwnd(hwnd);
        FLYOUT_HWND_RAW.store(hwnd.0 as isize, Ordering::Release);

        let renderer = D2dRenderer::new(hwnd).ok();
        {
            let mut g = flyout_lock().lock();
            g.hwnd = hwnd;
            g.bar_hwnd = bar_hwnd;
            g.worker = Some(worker);
            g.tray = Some(tray);
            g.palette = palette;
            g.renderer = renderer;
            g.icons = Some(icons);
        }
        hwnd
    }
}

pub fn update_flyout_theme(palette: TaskbarPalette) {
    let hwnd = {
        let mut g = flyout_lock().lock();
        g.palette = palette;
        g.hwnd
    };
    if !hwnd.0.is_null() {
        apply_acrylic_backdrop(
            hwnd,
            palette.mode,
            palette.backdrop,
            true,
            palette.dwm_border_colorref,
        );
        invalidate_flyout(hwnd);
    }
    let osd_hwnd = {
        let mut g = osd_lock().lock();
        g.palette = palette;
        g.hwnd
    };
    if !osd_hwnd.0.is_null() {
        apply_acrylic_backdrop(
            osd_hwnd,
            palette.mode,
            palette.backdrop,
            true,
            palette.dwm_border_colorref,
        );
        invalidate_flyout(osd_hwnd);
    }
}

pub fn is_any_flyout_visible() -> bool {
    FLYOUT_VISIBLE.load(Ordering::Acquire)
}

pub fn is_flyout_visible_kind(kind: &FlyoutKind) -> bool {
    let g = flyout_lock().lock();
    g.visible && &g.kind == kind
}

thread_local! {
    /// Active DWM thumbnails owned by the UI thread for `FlyoutKind::AltTab`: `(src_hwnd, hthumbnail)`.
    static ALT_TAB_THUMBS: RefCell<Vec<(isize, isize)>> = const { RefCell::new(Vec::new()) };
}

fn clear_alt_tab_thumbnails() {
    ALT_TAB_THUMBS.with(|cell| {
        let mut list = cell.borrow_mut();
        for (_, hthumb) in list.drain(..) {
            if hthumb != 0 {
                unsafe {
                    let _ = DwmUnregisterThumbnail(hthumb);
                }
            }
        }
    });
}

fn update_alt_tab_thumbnail(flyout_hwnd: HWND, src_hwnd: isize, slot: RectF) -> bool {
    let hthumb = ALT_TAB_THUMBS.with(|cell| {
        let mut list = cell.borrow_mut();
        if let Some((_, existing)) = list.iter().find(|(h, _)| *h == src_hwnd) {
            return Some(*existing);
        }
        let mut registered: isize = 0;
        let ok = unsafe {
            DwmRegisterThumbnail(
                flyout_hwnd,
                HWND(src_hwnd as *mut _),
            )
        };
        if let Ok(t) = ok {
            registered = t;
            if registered != 0 {
                list.push((src_hwnd, registered));
                return Some(registered);
            }
        }
        let _ = registered;
        None
    });
    let Some(thumb) = hthumb else {
        return false;
    };
    let dest = if let Ok(src_sz) = unsafe { DwmQueryThumbnailSourceSize(thumb) } {
        if src_sz.cx > 0 && src_sz.cy > 0 {
            let sw = src_sz.cx as f32;
            let sh = src_sz.cy as f32;
            let scale_fit = (slot.w / sw).min(slot.h / sh).min(1.0);
            let dw = (sw * scale_fit).round().max(1.0);
            let dh = (sh * scale_fit).round().max(1.0);
            let dx = (slot.x + (slot.w - dw) * 0.5).round();
            let dy = (slot.y + (slot.h - dh) * 0.5).round();
            RECT {
                left: dx as i32,
                top: dy as i32,
                right: (dx + dw) as i32,
                bottom: (dy + dh) as i32,
            }
        } else {
            RECT {
                left: slot.x.round() as i32,
                top: slot.y.round() as i32,
                right: (slot.x + slot.w).round() as i32,
                bottom: (slot.y + slot.h).round() as i32,
            }
        }
    } else {
        RECT {
            left: slot.x.round() as i32,
            top: slot.y.round() as i32,
            right: (slot.x + slot.w).round() as i32,
            bottom: (slot.y + slot.h).round() as i32,
        }
    };
    let props = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION
            | DWM_TNP_OPACITY
            | DWM_TNP_VISIBLE
            | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: dest,
        rcSource: RECT::default(),
        opacity: 255,
        fVisible: BOOL(1),
        fSourceClientAreaOnly: BOOL(0),
    };
    unsafe { DwmUpdateThumbnailProperties(thumb, &props).is_ok() }
}

fn retain_alt_tab_thumbnails(active_srcs: &[isize]) {
    ALT_TAB_THUMBS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(src, hthumb)| {
            if active_srcs.contains(src) {
                true
            } else {
                if *hthumb != 0 {
                    unsafe {
                        let _ = DwmUnregisterThumbnail(*hthumb);
                    }
                }
                false
            }
        });
    });
}

fn alt_tab_layout_dims(win_count: usize, s: f32) -> (usize, i32, i32, f32, f32, f32, f32) {
    let cols = win_count.clamp(1, 5);
    let rows = ((win_count.max(1) + cols - 1) / cols).clamp(1, 3);
    let pad = 18.0 * s;
    let hdr_h = 34.0 * s;
    let gap = 12.0 * s;
    let card_w = 212.0 * s;
    let card_h = 156.0 * s;
    let w_px = (pad * 2.0 + cols as f32 * card_w + (cols.saturating_sub(1)) as f32 * gap).round() as i32;
    let h_px = (pad * 2.0 + hdr_h + rows as f32 * card_h + (rows.saturating_sub(1)) as f32 * gap).round() as i32;
    (cols, w_px, h_px, pad, hdr_h, gap, card_w)
}

pub fn alt_tab_step(
    delta: i32,
    via_touchpad: bool,
    anchor_bar_rect: RECT,
    scale: f32,
    cfg: Config,
) {
    let (hwnd, already_open) = {
        let mut g = flyout_lock().lock();
        if g.visible && matches!(g.kind, FlyoutKind::AltTab) {
            let len = g.alt_tab_windows.len();
            if len > 0 {
                let next = (g.alt_tab_selected as isize + delta as isize).rem_euclid(len as isize) as usize;
                g.alt_tab_selected = next;
                g.alt_tab_via_touchpad = via_touchpad;
            }
            (g.hwnd, true)
        } else {
            (g.hwnd, false)
        }
    };
    if hwnd.0.is_null() {
        return;
    }
    if already_open {
        invalidate_flyout(hwnd);
        return;
    }

    clear_alt_tab_thumbnails();
    let own_pid = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() };
    let windows = window_tracker::enumerate_taskbar_windows(own_pid, &std::collections::HashSet::new());
    if windows.is_empty() {
        return;
    }
    let selected = if windows.len() >= 2 {
        if delta >= 0 { 1 } else { windows.len() - 1 }
    } else {
        0
    };

    let preset = load_shared_theme_preset().unwrap_or_default();
    let (sys_mode, accent_rgb) = crate::win_util::read_system_theme_and_accent();
    let palette = TaskbarPalette::from_preset(preset, sys_mode, accent_rgb);
    let s = scale.max(0.75);
    let (cols, w_px, h_px, _, _, _, _) = alt_tab_layout_dims(windows.len(), s);

    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (x, y) = unsafe {
        let hmon = MonitorFromRect(&anchor_bar_rect, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let work = mi.rcWork;
            let x = work.left + ((work.right - work.left) - w_px) / 2;
            let y = work.top + ((work.bottom - work.top) - h_px) / 2;
            (x, y)
        } else {
            (200, 160)
        }
    };

    {
        let mut g = flyout_lock().lock();
        g.visible = true;
        g.in_context_menu = false;
        g.kind = FlyoutKind::AltTab;
        g.active_preset = preset;
        g.palette = palette;
        g.scale = s;
        g.width = w_px as f32;
        g.height = h_px as f32;
        g.anchor_bar_rect = anchor_bar_rect;
        g.target_x = x;
        g.target_y = y;
        g.last_applied_y = y;
        g.cfg = cfg;
        g.alt_tab_windows = windows;
        g.alt_tab_selected = selected;
        g.alt_tab_cols = cols;
        g.alt_tab_via_touchpad = via_touchpad;
        g.hover_idx = None;
        g.scroll_viewport = RectF::default();
        g.scroll_content_h = 0.0;
        g.scroll_max = 0.0;
        g.anim.open_progress.snap_to(1.0);
        g.anim.scroll_y.snap_to(0.0);
        g.last_anim_tick = None;
        g.tiles_animating = false;
    }
    FLYOUT_OPEN_GEN.fetch_add(1, Ordering::AcqRel);
    update_cached_flyout_rect(x, y, w_px, h_px);
    update_cached_bar_rect(anchor_bar_rect);
    set_flyout_in_menu(false);
    FLYOUT_VISIBLE.store(true, Ordering::Release);
    install_flyout_mouse_hook();
    resize_flyout_renderer(w_px.max(1) as u32, h_px.max(1) as u32);
    apply_acrylic_backdrop(hwnd, palette.mode, palette.backdrop, true, palette.dwm_border_colorref);
    unsafe {
        let _ = KillTimer(hwnd, TIMER_IDLE_TRIM);
        let _ = KillTimer(hwnd, TIMER_FLYOUT_TICK);
        let _ = KillTimer(hwnd, TIMER_ANIM);
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
            w_px,
            h_px,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    invalidate_flyout(hwnd);
}

pub fn alt_tab_nav(dx: i32, dy: i32) {
    let hwnd = {
        let mut g = flyout_lock().lock();
        if !g.visible || !matches!(g.kind, FlyoutKind::AltTab) {
            return;
        }
        let len = g.alt_tab_windows.len();
        if len == 0 {
            return;
        }
        let cols = g.alt_tab_cols.max(1) as isize;
        let step = dx as isize + dy as isize * cols;
        g.alt_tab_selected = (g.alt_tab_selected as isize + step).rem_euclid(len as isize) as usize;
        g.hwnd
    };
    invalidate_flyout(hwnd);
}

pub fn alt_tab_commit() {
    let target = {
        let g = flyout_lock().lock();
        if !g.visible || !matches!(g.kind, FlyoutKind::AltTab) {
            return;
        }
        g.alt_tab_windows.get(g.alt_tab_selected).map(|w| w.hwnd)
    };
    hide_flyout();
    if let Some(hwnd_raw) = target {
        window_tracker::activate_or_toggle_window(hwnd_raw, false, false);
    }
}

pub fn alt_tab_cancel() {
    if is_flyout_visible_kind(&FlyoutKind::AltTab) {
        hide_flyout();
    }
}

pub fn hide_flyout() {
    clear_alt_tab_thumbnails();
    let (hwnd, bar_hwnd) = {
        let mut g = flyout_lock().lock();
        if !g.visible {
            return;
        }
        g.visible = false;
        g.in_context_menu = false;
        g.tray_menu_owner_pid = None;
        g.tray_menu_started = None;
        g.dragging = DragSlider::None;
        g.hover_slider = DragSlider::None;
        g.hover_idx = None;
        g.cal_hover_cell = None;
        g.last_hide_at = Some(Instant::now());
        g.last_hidden_kind = Some(g.kind.clone());
        g.last_anim_tick = None;
        g.tiles_animating = false;
        (g.hwnd, g.bar_hwnd)
    };
    FLYOUT_VISIBLE.store(false, Ordering::Release);
    set_flyout_in_menu(false);
    uninstall_flyout_mouse_hook();
    if !hwnd.0.is_null() {
        unsafe {
            let _ = KillTimer(hwnd, TIMER_FLYOUT_TICK);
            let _ = KillTimer(hwnd, TIMER_ANIM);
            let _ = KillTimer(hwnd, TIMER_TRAY_MENU_WATCH);
            let _ = KillTimer(hwnd, TIMER_TASKVIEW_REFRESH);
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = SetTimer(hwnd, TIMER_IDLE_TRIM, IDLE_TRIM_DELAY_MS, None);
        }
    }
    if !bar_hwnd.0.is_null() {
        unsafe {
            let _ = InvalidateRect(bar_hwnd, None, false);
        }
    }
}

pub fn toggle_flyout(
    kind: FlyoutKind,
    anchor_bar_rect: RECT,
    anchor_x: i32,
    position: TaskbarPosition,
    scale: f32,
    cfg: Config,
    _palette: TaskbarPalette,
    items: Vec<TaskbarItem>,
) {
    let (hwnd, worker, tray, calendar_collapsed) = {
        let g = flyout_lock().lock();
        if g.visible && g.kind == kind {
            drop(g);
            hide_flyout();
            return;
        }
        if !g.visible {
            if let (Some(prev_t), Some(prev_k)) = (g.last_hide_at, g.last_hidden_kind.as_ref()) {
                if prev_k == &kind && prev_t.elapsed() < TOGGLE_DEBOUNCE {
                    return;
                }
            }
        }
        (
            g.hwnd,
            g.worker.clone(),
            g.tray.clone(),
            g.calendar_collapsed,
        )
    };
    if hwnd.0.is_null() {
        return;
    }
    clear_alt_tab_thumbnails();

    // Cancel deferred idle trim since user re-opened the flyout.
    unsafe {
        let _ = KillTimer(hwnd, TIMER_IDLE_TRIM);
    }

    let preset = load_shared_theme_preset().unwrap_or_default();
    let (sys_mode, accent_rgb) = crate::win_util::read_system_theme_and_accent();
    let palette = TaskbarPalette::from_preset(preset, sys_mode, accent_rgb);

    // Zero-lag warm cache read (no synchronous COM/WinRT/WLAN/DDC-CI on UI thread!).
    let cache = worker
        .as_ref()
        .map(|w| w.cache().lock().clone())
        .unwrap_or_default();

    let layouts = if matches!(kind, FlyoutKind::KeyboardLayouts) {
        sys_info::list_keyboard_layouts()
    } else {
        Vec::new()
    };

    let tray_prefs = if matches!(kind, FlyoutKind::TrayOverflow) {
        load_tray_prefs()
    } else {
        TrayPrefs::default()
    };
    let tray_apps = if matches!(kind, FlyoutKind::TrayOverflow) {
        tray.as_ref()
            .map(|t| t.overflow_entries(&cfg, &tray_prefs))
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let (vd_snapshot, tv_windows) = if matches!(kind, FlyoutKind::TaskView) {
        let mut snap = window_tracker::query_virtual_desktops();
        let ids: Vec<[u8; 16]> = snap.desktops.iter().map(|d| d.id).collect();
        let cur_id = snap
            .desktops
            .get(snap.current_idx)
            .map(|d| d.id)
            .unwrap_or([0u8; 16]);
        let own_pid = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() };
        let all_wins =
            window_tracker::enumerate_all_desktop_windows(own_pid, &std::collections::HashSet::new(), &ids, cur_id);
        for d in &mut snap.desktops {
            d.window_count = all_wins.iter().filter(|w| w.desktop_id == Some(d.id)).count();
        }
        (snap, all_wins)
    } else {
        (VirtualDesktopSnapshot::default(), Vec::new())
    };

    let s = scale.max(0.75);
    let mon_left = anchor_bar_rect.left;
    let mon_right = anchor_bar_rect.right;
    let expand_val = if calendar_collapsed { 0.0 } else { 1.0 };
    let (w_dip, h_dip) = match &kind {
        FlyoutKind::QuickSettings => (
            368.0,
            qs_height_dip(QuickSettingsPage::Main, cache.snapshot.brightness_pct.is_some()),
        ),
        FlyoutKind::Calendar => (CAL_WIDTH_DIP, calendar_height_dip(expand_val)),
        FlyoutKind::Media => (356.0, 448.0),
        FlyoutKind::TaskView => {
            let max_mon_w = ((mon_right - mon_left).max(460) as f32 / s) - 32.0;
            let tv_w = 760.0_f32.min(max_mon_w).max(460.0);
            let win_count = vd_snapshot
                .desktops
                .get(vd_snapshot.current_idx)
                .map(|d| d.window_count)
                .unwrap_or(tv_windows.len());
            let rows = ((win_count.max(1) + 2) / 3).clamp(1, 3);
            let grid_h = (rows as f32 * 108.0).clamp(130.0, 334.0);
            (tv_w, 46.0 + grid_h + 114.0 + 24.0)
        }
        FlyoutKind::WindowGroup { item_key } => {
            let count = items
                .iter()
                .find(|i| &i.key == item_key)
                .map(|i| i.windows.len())
                .unwrap_or(1)
                .clamp(1, 6);
            (320.0, 62.0 + count as f32 * 44.0)
        }
        FlyoutKind::KeyboardLayouts => {
            let count = layouts.len().clamp(1, 6);
            (280.0, 56.0 + count as f32 * 44.0)
        }
        FlyoutKind::TrayOverflow => tray_overflow_size_dip(tray_apps.len()),
        FlyoutKind::AltTab => (640.0, 220.0),
    };
    let w_px = (w_dip * s).round() as i32;
    let h_px = (h_dip * s).round() as i32;
    let x = match &kind {
        FlyoutKind::QuickSettings | FlyoutKind::Calendar | FlyoutKind::KeyboardLayouts => {
            (mon_right - w_px - (12.0 * s).round() as i32).max(mon_left + 8)
        }
        FlyoutKind::TrayOverflow
        | FlyoutKind::Media
        | FlyoutKind::TaskView
        | FlyoutKind::AltTab
        | FlyoutKind::WindowGroup { .. } => {
            (anchor_x - w_px / 2).clamp(mon_left + 8, (mon_right - w_px - 8).max(mon_left + 8))
        }
    };
    let target_y = compute_flyout_y(anchor_bar_rect, position, h_px, s);
    let smooth = cfg.smooth_animations;
    let slide_offset = if smooth {
        let dir = if position == TaskbarPosition::Bottom {
            1
        } else {
            -1
        };
        dir * (12.0 * s).round() as i32
    } else {
        0
    };
    let initial_y = target_y + slide_offset;

    let lt = unsafe { GetLocalTime() };
    let is_calendar = matches!(kind, FlyoutKind::Calendar);
    let is_qs = matches!(kind, FlyoutKind::QuickSettings);
    let is_tray = matches!(kind, FlyoutKind::TrayOverflow);

    {
        let mut g = flyout_lock().lock();
        g.visible = true;
        g.in_context_menu = false;
        g.kind = kind;
        g.qs_page = QuickSettingsPage::Main;
        g.wifi_tab = WifiTab::Available;
        g.active_preset = preset;
        g.palette = palette;
        g.scale = s;
        g.width = w_px as f32;
        g.height = h_px as f32;
        g.anchor_bar_rect = anchor_bar_rect;
        g.position = position;
        g.target_x = x;
        g.target_y = target_y;
        g.last_applied_y = initial_y;
        g.cfg = cfg;
        g.tray_prefs = tray_prefs;
        g.snapshot = cache.snapshot;
        g.wifi_networks = cache.wifi_networks;
        g.wifi_location_blocked = cache.wifi_location_blocked;
        g.bluetooth_devices = cache.bluetooth_devices;
        g.audio_sessions = cache.audio_sessions;
        g.notifications = cache.notifications;
        g.dnd_enabled = cache.dnd_enabled;
        g.loading_wifi = cache.loading_wifi;
        g.loading_bluetooth = cache.loading_bluetooth;
        g.busy_bt_address = cache.busy_bt_address;
        g.loading_audio = cache.loading_audio;
        g.app_slider_rects.clear();
        g.tray_icon_rects.clear();
        g.items = items;
        g.tv_selected_desktop = vd_snapshot.current_idx;
        g.vd_snapshot = vd_snapshot;
        g.tv_windows = tv_windows;
        g.layouts = layouts;
        g.tray_apps = tray_apps;
        g.cal_year = lt.wYear as i32;
        g.cal_month = lt.wMonth as u32;
        g.cal_hover_cell = None;
        g.cal_cell_rects.clear();
        g.cal_grid_rect = RectF::default();
        g.hover_idx = None;
        g.hover_slider = DragSlider::None;
        g.dragging = DragSlider::None;
        g.scroll_viewport = RectF::default();
        g.scroll_content_h = 0.0;
        g.scroll_max = 0.0;
        g.last_badge_status = (g.notifications.len(), g.dnd_enabled);
        g.recreate_retry_pending = false;

        // Initialize animations cleanly.
        let vol_frac = g.snapshot.audio.volume_pct as f32 / 100.0;
        let bright_frac = g.snapshot.brightness_pct.unwrap_or(50) as f32 / 100.0;
        g.anim.slider_vol.snap_to(vol_frac);
        g.anim.slider_bright.snap_to(bright_frac);
        g.anim.page_slide.snap_to(0.0);
        g.anim.scroll_y.snap_to(0.0);
        g.anim.knob_scale.snap_to(1.0);
        g.anim.calendar_expand.snap_to(expand_val);
        g.anim.tile_hover.clear();
        g.anim.tile_active.clear();
        g.tiles_animating = false;
        if smooth {
            g.anim.open_progress.snap_to(0.0);
            g.anim.open_progress.animate_to(1.0, 170.0);
            g.last_anim_tick = Some(Instant::now());
        } else {
            g.anim.open_progress.snap_to(1.0);
            g.last_anim_tick = None;
        }
    }
    FLYOUT_OPEN_GEN.fetch_add(1, Ordering::AcqRel);
    update_cached_flyout_rect(x, initial_y, w_px, h_px);
    update_cached_bar_rect(anchor_bar_rect);
    set_flyout_in_menu(false);
    FLYOUT_VISIBLE.store(true, Ordering::Release);
    install_flyout_mouse_hook();

    resize_flyout_renderer(w_px.max(1) as u32, h_px.max(1) as u32);

    apply_acrylic_backdrop(
        hwnd,
        palette.mode,
        palette.backdrop,
        true,
        palette.dwm_border_colorref,
    );
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            initial_y,
            w_px,
            h_px,
            SWP_SHOWWINDOW,
        );
        if is_calendar {
            let _ = SetTimer(hwnd, TIMER_FLYOUT_TICK, 1000, None);
        } else {
            let _ = KillTimer(hwnd, TIMER_FLYOUT_TICK);
        }
        if smooth {
            let _ = SetTimer(hwnd, TIMER_ANIM, ANIM_FRAME_MS, None);
        }
        force_foreground(hwnd);
        let _ = InvalidateRect(hwnd, None, false);
    }

    // Trigger non-blocking background refreshes after window is already on screen!
    if is_qs {
        if let Some(w) = worker {
            w.send(SysCmd::RefreshQuickSettingsSnapshot(hwnd.0 as isize));
        }
    } else if is_calendar {
        if let Some(w) = worker {
            w.send(SysCmd::RefreshNotifications);
        }
    } else if is_tray {
        if let Some(t) = tray {
            t.refresh_async();
        }
    }
}

pub fn notify_flyout_icon_ready() {
    let (hwnd, vis) = {
        let g = flyout_lock().lock();
        (g.hwnd, g.visible)
    };
    if vis && !hwnd.0.is_null() {
        invalidate_flyout(hwnd);
    }
}

pub fn refresh_flyout_windows(items: Vec<TaskbarItem>) {
    let (hwnd, vis, is_tv, is_wg) = {
        let mut g = flyout_lock().lock();
        let tv = matches!(g.kind, FlyoutKind::TaskView);
        let wg = matches!(g.kind, FlyoutKind::WindowGroup { .. });
        if g.visible && (tv || wg) {
            g.items = items;
        }
        (g.hwnd, g.visible, tv, wg)
    };
    if vis && is_tv {
        refresh_taskview_state();
        invalidate_flyout(hwnd);
    } else if vis && is_wg && !hwnd.0.is_null() {
        invalidate_flyout(hwnd);
    }
}

fn refresh_taskview_state() {
    let mut snap = window_tracker::query_virtual_desktops();
    let ids: Vec<[u8; 16]> = snap.desktops.iter().map(|d| d.id).collect();
    let cur_id = snap
        .desktops
        .get(snap.current_idx)
        .map(|d| d.id)
        .unwrap_or([0u8; 16]);
    let own_pid = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() };
    let all_wins = window_tracker::enumerate_all_desktop_windows(
        own_pid,
        &std::collections::HashSet::new(),
        &ids,
        cur_id,
    );
    for d in &mut snap.desktops {
        d.window_count = all_wins.iter().filter(|w| w.desktop_id == Some(d.id)).count();
    }
    let mut g = flyout_lock().lock();
    g.tv_selected_desktop = snap.current_idx;
    g.vd_snapshot = snap;
    g.tv_windows = all_wins;
}

pub fn on_flyout_sys_updated() {
    let worker = { flyout_lock().lock().worker.clone() };
    let Some(w) = worker else {
        return;
    };
    let cache = w.cache().lock().clone();

    let (hwnd, vis, need_anim) = {
        let mut g = flyout_lock().lock();
        if !g.visible {
            return;
        }
        let dragging = g.dragging;
        let smooth = g.cfg.smooth_animations;
        let prev_vol = g.snapshot.audio.volume_pct;
        let prev_bright = g.snapshot.brightness_pct;
        let prev_radio_vol = g.snapshot.radio.volume_pct;
        let prev_sessions = g.audio_sessions.clone();

        g.snapshot = cache.snapshot;
        if dragging == DragSlider::RadioVolume {
            g.snapshot.radio.volume_pct = prev_radio_vol;
        }
        g.wifi_networks = cache.wifi_networks;
        g.wifi_location_blocked = cache.wifi_location_blocked;
        g.bluetooth_devices = cache.bluetooth_devices;
        g.loading_wifi = cache.loading_wifi;
        g.loading_bluetooth = cache.loading_bluetooth;
        g.busy_bt_address = cache.busy_bt_address;
        g.loading_audio = cache.loading_audio;

        // Preserve active slider drags so background refreshes never fight the user's cursor.
        if dragging == DragSlider::Volume {
            g.snapshot.audio.volume_pct = prev_vol;
            g.anim.slider_vol.snap_to(prev_vol as f32 / 100.0);
        } else if prev_vol != g.snapshot.audio.volume_pct {
            let tgt = g.snapshot.audio.volume_pct as f32 / 100.0;
            if smooth {
                g.anim.slider_vol.animate_to(tgt, 120.0);
            } else {
                g.anim.slider_vol.snap_to(tgt);
            }
        }

        if dragging == DragSlider::Brightness {
            g.snapshot.brightness_pct = prev_bright;
            if let Some(p) = prev_bright {
                g.anim.slider_bright.snap_to(p as f32 / 100.0);
            }
        } else if prev_bright != g.snapshot.brightness_pct {
            if let Some(p) = g.snapshot.brightness_pct {
                let tgt = p as f32 / 100.0;
                if smooth {
                    g.anim.slider_bright.animate_to(tgt, 120.0);
                } else {
                    g.anim.slider_bright.snap_to(tgt);
                }
            }
        }

        g.audio_sessions = cache.audio_sessions;
        if let DragSlider::AppSession(pid) = dragging {
            if let Some(old_s) = prev_sessions.iter().find(|s| s.pid == pid) {
                if let Some(cur_s) = g.audio_sessions.iter_mut().find(|s| s.pid == pid) {
                    cur_s.volume_pct = old_s.volume_pct;
                    cur_s.muted = old_s.muted;
                }
            }
        }

        let rel = matches!(g.kind, FlyoutKind::QuickSettings | FlyoutKind::Media);
        let anim_needed = rel && g.anim.is_animating();
        if anim_needed && g.last_anim_tick.is_none() {
            g.last_anim_tick = Some(Instant::now());
        }
        (g.hwnd, rel, anim_needed)
    };

    if need_anim {
        start_anim_timer(hwnd);
    }
    if vis && !hwnd.0.is_null() {
        invalidate_flyout(hwnd);
    }
}

fn tray_overflow_size_dip(count: usize) -> (f32, f32) {
    let cols = count.clamp(1, 4);
    let rows = ((count.max(1) + 3) / 4).clamp(1, 4);
    let cell_sz = 34.0;
    let gap = 4.0;
    let pad = 8.0;
    let tip_h = 18.0;
    let w = (cols as f32 * cell_sz + cols.saturating_sub(1) as f32 * gap + pad * 2.0).max(96.0);
    let h = rows as f32 * cell_sz + rows.saturating_sub(1) as f32 * gap + pad * 2.0 + tip_h;
    (w, h)
}

pub fn on_flyout_tray_updated() {
    let (tray, cfg, prefs, vis, hwnd) = {
        let g = flyout_lock().lock();
        (
            g.tray.clone(),
            g.cfg.clone(),
            g.tray_prefs.clone(),
            g.visible && matches!(g.kind, FlyoutKind::TrayOverflow),
            g.hwnd,
        )
    };
    if !vis {
        return;
    }
    let Some(t) = tray else {
        return;
    };
    let entries = t.overflow_entries(&cfg, &prefs);
    let resize_info = {
        let mut g = flyout_lock().lock();
        if !g.visible || !matches!(g.kind, FlyoutKind::TrayOverflow) {
            return;
        }
        g.tray_apps = entries;
        let s = g.scale;
        let (w_dip, h_dip) = tray_overflow_size_dip(g.tray_apps.len());
        let w_px = (w_dip * s).round() as i32;
        let h_px = (h_dip * s).round() as i32;
        if (w_px as f32 - g.width).abs() > 1.0 || (h_px as f32 - g.height).abs() > 1.0 {
            let new_x = (g.target_x + g.width.round() as i32 / 2 - w_px / 2).max(g.anchor_bar_rect.left + 8);
            let new_y = compute_flyout_y(g.anchor_bar_rect, g.position, h_px, s);
            g.width = w_px as f32;
            g.height = h_px as f32;
            g.target_x = new_x;
            g.target_y = new_y;
            g.last_applied_y = new_y;
            Some((new_x, new_y, w_px, h_px))
        } else {
            None
        }
    };
    if let Some((x, y, w_px, h_px)) = resize_info {
        update_cached_flyout_rect(x, y, w_px, h_px);
        resize_flyout_renderer(w_px.max(1) as u32, h_px.max(1) as u32);
        unsafe {
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w_px, h_px, SWP_NOACTIVATE);
        }
    }
    invalidate_flyout(hwnd);
}

pub fn on_flyout_notifs_updated() {
    let worker = { flyout_lock().lock().worker.clone() };
    let Some(w) = worker else {
        return;
    };
    let (notifs, dnd) = {
        let cache = w.cache();
        let c = cache.lock();
        (c.notifications.clone(), c.dnd_enabled)
    };
    let (hwnd, bar_hwnd, vis_cal, badge_changed) = {
        let mut g = flyout_lock().lock();
        g.notifications = notifs;
        g.dnd_enabled = dnd;
        let new_badge = (g.notifications.len(), g.dnd_enabled);
        let changed = new_badge != g.last_badge_status;
        g.last_badge_status = new_badge;
        (
            g.hwnd,
            g.bar_hwnd,
            g.visible && matches!(g.kind, FlyoutKind::Calendar),
            changed,
        )
    };
    if vis_cal && !hwnd.0.is_null() {
        invalidate_flyout(hwnd);
    }
    if badge_changed && !bar_hwnd.0.is_null() {
        unsafe {
            let _ = InvalidateRect(bar_hwnd, None, false);
        }
    }
}

pub fn tick_background_focus_timer(bar_hwnd: HWND) {
    let (completed_mins, worker, hwnd, cal_visible) = {
        let mut g = flyout_lock().lock();
        let finished = g.focus_timer.tick();
        let mins = if finished {
            Some(g.focus_timer.preset_mins)
        } else {
            None
        };
        (
            mins,
            g.worker.clone(),
            g.hwnd,
            g.visible && matches!(g.kind, FlyoutKind::Calendar),
        )
    };

    if let Some(mins) = completed_mins {
        if let Some(w) = worker {
            w.send(SysCmd::PushLocalNotification {
                app_name: "Focus Timer".to_string(),
                title: "Focus session complete".to_string(),
                body: format!("{mins} minute session finished."),
                source: NotificationSource::FocusTimer,
            });
        }
        if !bar_hwnd.0.is_null() {
            unsafe {
                let _ = InvalidateRect(bar_hwnd, None, false);
            }
        }
    }
    if cal_visible && !hwnd.0.is_null() {
        invalidate_flyout(hwnd);
    }
}

pub fn notification_badge_status() -> (usize, bool) {
    let worker = { flyout_lock().lock().worker.clone() };
    let Some(w) = worker else {
        return (0, false);
    };
    let cache = w.cache();
    let c = cache.lock();
    (c.notifications.len(), c.dnd_enabled)
}

fn step_animations(hwnd: HWND) {
    let now = Instant::now();
    let (
        should_redraw,
        keep_running,
        pos_update,
        size_update,
    ) = {
        let mut g = flyout_lock().lock();
        if !g.visible {
            g.last_anim_tick = None;
            return;
        }
        let dt_ms = g
            .last_anim_tick
            .map(|prev| (now.saturating_duration_since(prev).as_secs_f32() * 1000.0).clamp(1.0, 50.0))
            .unwrap_or(16.0);
        g.last_anim_tick = Some(now);

        let mut moving = g.anim.step(dt_ms);

        // Step per-tile hover/active smoothing for Quick Settings Main page.
        if matches!(g.kind, FlyoutKind::QuickSettings) && g.qs_page == QuickSettingsPage::Main {
            let active_flags = [
                g.snapshot.wifi.connected || g.snapshot.wifi.radio_on,
                g.snapshot.bluetooth_on,
                g.snapshot.airplane_mode,
                matches!(g.snapshot.power_mode, Some(PowerMode::HighPerformance)),
                g.snapshot.night_light_on,
                g.palette.mode == ThemeMode::Dark,
                g.snapshot.hotspot_on,
                false,
                false,
            ];
            let hovered_tile = g.hover_idx.and_then(|idx| {
                g.zones.get(idx).and_then(|z| match z.action {
                    FlyoutAction::ToggleWifiRadio | FlyoutAction::OpenWifiPage => Some(0),
                    FlyoutAction::ToggleBluetoothRadio | FlyoutAction::OpenBluetoothPage => Some(1),
                    FlyoutAction::ToggleAirplaneInPlace => Some(2),
                    FlyoutAction::CyclePowerMode => Some(3),
                    FlyoutAction::ToggleNightLight => Some(4),
                    FlyoutAction::ToggleTheme => Some(5),
                    FlyoutAction::ToggleHotspotInPlace => Some(6),
                    FlyoutAction::OpenThemesPage => Some(7),
                    FlyoutAction::OpenProjectPage => Some(8),
                    _ => None,
                })
            });
            let tiles_moving = g.anim.step_tiles(dt_ms, hovered_tile, &active_flags);
            g.tiles_animating = tiles_moving;
            moving |= tiles_moving;
        } else {
            g.tiles_animating = false;
        }

        let s = g.scale;
        let mut sz_dims = None;
        if matches!(g.kind, FlyoutKind::Calendar) {
            let h_px = (calendar_height_dip(g.anim.calendar_expand.current) * s).round() as i32;
            if (h_px as f32 - g.height).abs() >= 1.0 {
                let w_px = g.width.round() as i32;
                let new_target_y = compute_flyout_y(g.anchor_bar_rect, g.position, h_px, s);
                g.height = h_px as f32;
                g.target_y = new_target_y;
                sz_dims = Some((g.target_x, w_px, h_px));
            }
        }

        let open_p = g.anim.open_progress.current;
        let dir = if g.position == TaskbarPosition::Bottom {
            1.0
        } else {
            -1.0
        };
        let desired_y = g.target_y + ((1.0 - open_p) * 12.0 * s * dir).round() as i32;
        let sz_upd = sz_dims.map(|(x, w_px, h_px)| {
            g.last_applied_y = desired_y;
            (x, desired_y, w_px, h_px)
        });
        let pos_upd = if sz_upd.is_none() && desired_y != g.last_applied_y {
            g.last_applied_y = desired_y;
            Some((g.target_x, desired_y, g.width.round() as i32, g.height.round() as i32))
        } else {
            None
        };

        let still_anim = moving || g.anim.is_animating();
        if !still_anim {
            g.last_anim_tick = None;
        }
        (true, still_anim, pos_upd, sz_upd)
    };

    if let Some((x, y, w_px, h_px)) = size_update {
        update_cached_flyout_rect(x, y, w_px, h_px);
        resize_flyout_renderer(w_px.max(1) as u32, h_px.max(1) as u32);
        unsafe {
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w_px, h_px, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    } else if let Some((x, y, w_px, h_px)) = pos_update {
        update_cached_flyout_rect(x, y, w_px, h_px);
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    if !keep_running {
        stop_anim_timer(hwnd);
    }
    if should_redraw {
        invalidate_flyout(hwnd);
    }
}

fn paint_flyout(hwnd: HWND) {
    let (
        mut renderer,
        icons,
        tray,
        kind,
        qs_page,
        active_preset,
        base_pal,
        s,
        w,
        h,
        snapshot,
        wifi_networks,
        wifi_location_blocked,
        wifi_tab,
        bluetooth_devices,
        audio_sessions,
        notifications,
        dnd_enabled,
        loading_wifi,
        loading_bluetooth,
        busy_bt_address,
        loading_audio,
        items,
        vd_snapshot,
        tv_windows,
        tv_selected_desktop,
        alt_tab_windows,
        alt_tab_selected,
        alt_tab_via_touchpad,
        layouts,
        tray_apps,
        cal_year,
        cal_month,
        cal_collapsed,
        cal_hover_cell,
        focus_timer,
        hover_idx,
        anim_open,
        anim_page_slide,
        anim_cal_expand,
        anim_vol,
        anim_bright,
        anim_knob_scale,
        anim_scroll_y,
        dragging_slider,
        tile_hover,
        tile_active,
        prev_retry,
    ) = {
        let mut g = flyout_lock().lock();
        let Some(r) = g.renderer.take() else {
            return;
        };
        (
            r,
            g.icons.clone(),
            g.tray.clone(),
            g.kind.clone(),
            g.qs_page,
            g.active_preset,
            g.palette,
            g.scale,
            g.width,
            g.height,
            g.snapshot.clone(),
            g.wifi_networks.clone(),
            g.wifi_location_blocked,
            g.wifi_tab,
            g.bluetooth_devices.clone(),
            g.audio_sessions.clone(),
            g.notifications.clone(),
            g.dnd_enabled,
            g.loading_wifi,
            g.loading_bluetooth,
            g.busy_bt_address,
            g.loading_audio,
            g.items.clone(),
            g.vd_snapshot.clone(),
            g.tv_windows.clone(),
            g.tv_selected_desktop,
            g.alt_tab_windows.clone(),
            g.alt_tab_selected,
            g.alt_tab_via_touchpad,
            g.layouts.clone(),
            g.tray_apps.clone(),
            g.cal_year,
            g.cal_month,
            g.calendar_collapsed,
            g.cal_hover_cell,
            g.focus_timer,
            g.hover_idx,
            g.anim.open_progress.current,
            g.anim.page_slide.current,
            g.anim.calendar_expand.current,
            g.anim.slider_vol.current,
            g.anim.slider_bright.current,
            g.anim.knob_scale.current,
            g.anim.scroll_y.current,
            g.dragging,
            g.anim.tile_hover.clone(),
            g.anim.tile_active.clone(),
            g.recreate_retry_pending,
        )
    };

    let pal = fade_palette(&base_pal, anim_open);
    let mut zones: Vec<HitZone> = Vec::new();
    let mut vol_slider_rect = RectF::default();
    let mut bright_slider_rect = RectF::default();
    let mut radio_slider_rect = RectF::default();
    let mut app_slider_rects: Vec<(u32, RectF)> = Vec::new();
    let mut tray_icon_rects: Vec<(RectF, TrayAppEntry)> = Vec::new();
    let mut cal_cell_rects: Vec<RectF> = Vec::new();
    let mut cal_grid_rect = RectF::default();
    let mut scroll_viewport = RectF::default();
    let mut scroll_content_h: f32 = 0.0;
    let mut scroll_max: f32 = 0.0;
    let mut target_recreated = false;

    if renderer.begin_draw().is_ok() {
        renderer.set_use_squircles(pal.use_squircles);
        renderer.clear(Rgba::rgb_u8(0, 0, 0, 0.0));

        // On Calendar flyout, draw two independent glass cards separated by a transparent 10 DIP gap.
        let is_dual_card = matches!(kind, FlyoutKind::Calendar);
        if !is_dual_card {
            renderer.draw_liquid_glass_panel(
                RectF::new(0.5, 0.5, w - 1.0, h - 1.0),
                14.0 * s,
                pal.flyout_top,
                pal.flyout_bot,
                pal.sheen_top,
                pal.rim_top,
                pal.rim_mid,
                pal.rim_bot,
            );
        }

        let pad = (14.0 * s).round();

        match &kind {
            FlyoutKind::QuickSettings => {
                let slide_dx = anim_page_slide * 36.0 * s;
                let clip_panel = RectF::new(1.0, 1.0, (w - 2.0).max(1.0), (h - 2.0).max(1.0));
                renderer.push_clip(clip_panel);

                match qs_page {
                    QuickSettingsPage::Main => {
                        renderer.draw_text(
                            "Quick Settings",
                            RectF::new(pad + slide_dx, pad - 2.0, w - pad * 2.0, 22.0 * s),
                            14.0 * s,
                            FontKind::SemiBold,
                            Align::Left,
                            pal.text,
                            true,
                        );

                        let cols = 3;
                        let gap = (8.0 * s).round();
                        let tile_w = ((w - pad * 2.0 - gap * 2.0) / 3.0).floor();
                        let tile_h = (64.0 * s).round();
                        let grid_y = pad + (28.0 * s).round();

                        let wifi_label = if snapshot.wifi.connected && !snapshot.wifi.ssid.is_empty()
                        {
                            snapshot.wifi.ssid.clone()
                        } else if snapshot.wifi.radio_on {
                            "Wi-Fi".to_string()
                        } else if snapshot.wifi.available {
                            "Wi-Fi Off".to_string()
                        } else {
                            "Wi-Fi".to_string()
                        };
                        let bt_label = if !snapshot.bluetooth_on {
                            "BT Off".to_string()
                        } else if snapshot.bluetooth_connected_count > 1 {
                            format!("{} connected", snapshot.bluetooth_connected_count)
                        } else if !snapshot.bluetooth_connected_name.is_empty() {
                            snapshot.bluetooth_connected_name.clone()
                        } else {
                            "Bluetooth".to_string()
                        };
                        let power_label = snapshot
                            .power_mode
                            .map(PowerMode::label)
                            .unwrap_or("Power")
                            .to_string();
                        let theme_label = if base_pal.mode == ThemeMode::Dark {
                            "Dark Mode".to_string()
                        } else {
                            "Light Mode".to_string()
                        };

                        struct TileSpec {
                            glyph: &'static str,
                            label: String,
                            active: bool,
                            primary: FlyoutAction,
                            chevron: Option<FlyoutAction>,
                        }

                        let tiles = [
                            TileSpec {
                                glyph: wifi_glyph(&snapshot.wifi),
                                label: wifi_label,
                                active: snapshot.wifi.connected || snapshot.wifi.radio_on,
                                primary: FlyoutAction::ToggleWifiRadio,
                                chevron: Some(FlyoutAction::OpenWifiPage),
                            },
                            TileSpec {
                                glyph: "\u{E702}",
                                label: bt_label,
                                active: snapshot.bluetooth_on,
                                primary: FlyoutAction::ToggleBluetoothRadio,
                                chevron: Some(FlyoutAction::OpenBluetoothPage),
                            },
                            TileSpec {
                                glyph: "\u{E709}",
                                label: "Airplane".to_string(),
                                active: snapshot.airplane_mode,
                                primary: FlyoutAction::ToggleAirplaneInPlace,
                                chevron: None,
                            },
                            TileSpec {
                                glyph: match snapshot.power_mode {
                                    Some(PowerMode::PowerSaver) => "\u{EC48}",
                                    Some(PowerMode::HighPerformance) => "\u{EC4A}",
                                    Some(PowerMode::Balanced) | None => "\u{EC49}",
                                },
                                label: power_label,
                                active: matches!(
                                    snapshot.power_mode,
                                    Some(PowerMode::HighPerformance | PowerMode::PowerSaver)
                                ),
                                primary: FlyoutAction::CyclePowerMode,
                                chevron: None,
                            },
                            TileSpec {
                                glyph: "\u{E708}",
                                label: "Night light".to_string(),
                                active: snapshot.night_light_on,
                                primary: FlyoutAction::ToggleNightLight,
                                chevron: None,
                            },
                            TileSpec {
                                glyph: "\u{E793}",
                                label: theme_label,
                                active: base_pal.mode == ThemeMode::Dark,
                                primary: FlyoutAction::ToggleTheme,
                                chevron: None,
                            },
                            TileSpec {
                                glyph: "\u{E704}",
                                label: "Hotspot".to_string(),
                                active: snapshot.hotspot_on,
                                primary: FlyoutAction::ToggleHotspotInPlace,
                                chevron: None,
                            },
                            TileSpec {
                                glyph: "\u{E790}",
                                label: "Themes".to_string(),
                                active: false,
                                primary: FlyoutAction::OpenThemesPage,
                                chevron: Some(FlyoutAction::OpenThemesPage),
                            },
                            TileSpec {
                                glyph: "\u{E7F4}",
                                label: "Project".to_string(),
                                active: false,
                                primary: FlyoutAction::OpenProjectPage,
                                chevron: Some(FlyoutAction::OpenProjectPage),
                            },
                        ];

                        for (i, tile) in tiles.into_iter().enumerate() {
                            let row = i / cols;
                            let col = i % cols;
                            let rx = pad + slide_dx + col as f32 * (tile_w + gap);
                            let ry = grid_y + row as f32 * (tile_h + gap);
                            let rect = RectF::new(rx, ry, tile_w, tile_h);

                            let base_idx = zones.len();
                            let chev_w = (26.0 * s).round();
                            let chev_r = RectF::new(rx + tile_w - chev_w, ry, chev_w, tile_h);
                            let hovered = hover_idx == Some(base_idx)
                                || (tile.chevron.is_some() && hover_idx == Some(base_idx + 1));

                            let h_amt = tile_hover
                                .get(i)
                                .copied()
                                .unwrap_or(if hovered { 1.0 } else { 0.0 });
                            let a_amt = tile_active
                                .get(i)
                                .copied()
                                .unwrap_or(if tile.active { 1.0 } else { 0.0 });

                            let base_top = lerp_rgba(pal.card_top, pal.flyout_card_hover, h_amt);
                            let base_bot = lerp_rgba(
                                pal.card_bot,
                                pal.flyout_card_hover.with_alpha(pal.flyout_card_hover.a * 0.72),
                                h_amt,
                            );
                            let top = lerp_rgba(base_top, pal.accent, a_amt);
                            let bot = lerp_rgba(base_bot, pal.accent_deep, a_amt);
                            let sheen = pal.sheen_top.with_alpha(
                                pal.sheen_top.a * lerp_f32(0.50, 0.85, h_amt.max(a_amt)),
                            );
                            let fg = lerp_rgba(pal.text, pal.accent_text, a_amt);

                            renderer.draw_liquid_glass_panel(
                                rect,
                                12.0 * s,
                                top,
                                bot,
                                sheen,
                                pal.rim_top,
                                pal.rim_mid,
                                pal.rim_bot,
                            );
                            renderer.draw_text(
                                tile.glyph,
                                RectF::new(rx, ry + 8.0 * s, tile_w, 24.0 * s),
                                16.0 * s,
                                FontKind::Glyph,
                                Align::Center,
                                fg,
                                false,
                            );
                            renderer.draw_text(
                                &tile.label,
                                RectF::new(rx + 4.0 * s, ry + 34.0 * s, tile_w - 8.0 * s, 22.0 * s),
                                11.0 * s,
                                FontKind::Medium,
                                Align::Center,
                                fg,
                                true,
                            );
                            if tile.chevron.is_some() {
                                renderer.draw_text(
                                    "\u{E76C}",
                                    RectF::new(
                                        rx + tile_w - 18.0 * s,
                                        ry + 6.0 * s,
                                        14.0 * s,
                                        16.0 * s,
                                    ),
                                    9.0 * s,
                                    FontKind::Glyph,
                                    Align::Center,
                                    fg.with_alpha(fg.a * 0.80),
                                    false,
                                );
                            }

                            zones.push(HitZone {
                                rect,
                                action: tile.primary,
                            });
                            if let Some(chev_act) = tile.chevron {
                                zones.push(HitZone {
                                    rect: chev_r,
                                    action: chev_act,
                                });
                            }
                        }

                        // Sliders (Brightness above Volume)
                        let mut cur_y = grid_y + 3.0 * (tile_h + gap) + (12.0 * s).round();
                        let icon_btn_w = (32.0 * s).round();
                        let row_h = (32.0 * s).round();
                        let pct_w = (38.0 * s).round();
                        let mixer_btn_w = (28.0 * s).round();
                        let track_x = pad + slide_dx + icon_btn_w + (8.0 * s).round();
                        let track_w =
                            (w - (pad + icon_btn_w + 8.0 * s) - pad - pct_w - mixer_btn_w - 8.0 * s)
                                .max(40.0);

                        if let Some(bpct) = snapshot.brightness_pct {
                            let b_icon_rect = RectF::new(pad + slide_dx, cur_y, icon_btn_w, row_h);
                            renderer.draw_text(
                                "\u{E706}",
                                b_icon_rect,
                                15.0 * s,
                                FontKind::Glyph,
                                Align::Center,
                                pal.text,
                                false,
                            );
                            bright_slider_rect = RectF::new(track_x, cur_y, track_w, row_h);
                            draw_slider(
                                &renderer,
                                bright_slider_rect,
                                anim_bright,
                                anim_knob_scale,
                                &pal,
                                s,
                            );
                            zones.push(HitZone {
                                rect: bright_slider_rect,
                                action: FlyoutAction::BrightnessSlider,
                            });
                            renderer.draw_text(
                                &format!("{bpct}%"),
                                RectF::new(track_x + track_w + 4.0 * s, cur_y, pct_w, row_h),
                                12.0 * s,
                                FontKind::Medium,
                                Align::Right,
                                pal.muted,
                                false,
                            );
                            cur_y += row_h + (8.0 * s).round();
                        }

                        let mute_rect = RectF::new(pad + slide_dx, cur_y, icon_btn_w, row_h);
                        let mute_hov = hover_idx == Some(zones.len());
                        if mute_hov {
                            draw_glass_card(&renderer, mute_rect, 9.0 * s, true, false, &pal);
                        }
                        renderer.draw_text(
                            volume_glyph(&snapshot.audio),
                            mute_rect,
                            15.0 * s,
                            FontKind::Glyph,
                            Align::Center,
                            pal.text,
                            false,
                        );
                        zones.push(HitZone {
                            rect: mute_rect,
                            action: FlyoutAction::ToggleMute,
                        });

                        vol_slider_rect = RectF::new(track_x, cur_y, track_w, row_h);
                        draw_slider(
                            &renderer,
                            vol_slider_rect,
                            anim_vol,
                            anim_knob_scale,
                            &pal,
                            s,
                        );
                        zones.push(HitZone {
                            rect: vol_slider_rect,
                            action: FlyoutAction::VolumeSlider,
                        });
                        renderer.draw_text(
                            &format!("{}%", snapshot.audio.volume_pct),
                            RectF::new(track_x + track_w + 4.0 * s, cur_y, pct_w, row_h),
                            12.0 * s,
                            FontKind::Medium,
                            Align::Right,
                            pal.muted,
                            false,
                        );
                        let mixer_r = RectF::new(
                            w - pad - mixer_btn_w + slide_dx,
                            cur_y + 2.0 * s,
                            mixer_btn_w,
                            row_h - 4.0 * s,
                        );
                        let mixer_hov = hover_idx == Some(zones.len());
                        draw_glass_card(&renderer, mixer_r, 7.0 * s, mixer_hov, false, &pal);
                        renderer.draw_text(
                            "\u{E9E9}",
                            mixer_r,
                            13.5 * s,
                            FontKind::Glyph,
                            Align::Center,
                            pal.text,
                            false,
                        );
                        zones.push(HitZone {
                            rect: mixer_r,
                            action: FlyoutAction::OpenAudioPage,
                        });

                        // Footer status strip
                        let foot_y = h - (40.0 * s).round();
                        renderer.draw_line(
                            pad + slide_dx,
                            foot_y,
                            w - pad + slide_dx,
                            foot_y,
                            pal.flyout_border,
                            1.0,
                        );
                        draw_vector_battery(
                            &renderer,
                            RectF::new(pad + slide_dx + 2.0 * s, foot_y + 6.0 * s, 24.0 * s, 26.0 * s),
                            &snapshot.battery,
                            &pal,
                            s,
                        );
                        renderer.draw_text(
                            &battery_summary(&snapshot.battery),
                            RectF::new(
                                pad + slide_dx + 30.0 * s,
                                foot_y + 6.0 * s,
                                w - pad * 2.0 - 68.0 * s,
                                26.0 * s,
                            ),
                            12.0 * s,
                            FontKind::Regular,
                            Align::Left,
                            pal.muted,
                            true,
                        );
                        let foot_btn = (30.0 * s).round();
                        let set_r = RectF::new(
                            w - pad - foot_btn + slide_dx,
                            foot_y + 5.0 * s,
                            foot_btn,
                            foot_btn,
                        );
                        let set_hov = hover_idx == Some(zones.len());
                        if set_hov {
                            draw_glass_card(&renderer, set_r, 7.0 * s, true, false, &pal);
                        }
                        renderer.draw_text(
                            "\u{E713}",
                            set_r,
                            14.0 * s,
                            FontKind::Glyph,
                            Align::Center,
                            pal.muted,
                            false,
                        );
                        zones.push(HitZone {
                            rect: set_r,
                            action: FlyoutAction::OpenSettingsApp,
                        });
                    }
                    QuickSettingsPage::Wifi => {
                        draw_subpage_header(
                            &renderer,
                            "Wi-Fi Networks",
                            pad + slide_dx,
                            w,
                            s,
                            &pal,
                            hover_idx,
                            &mut zones,
                        );
                        let wifi_is_on = snapshot.wifi.connected || snapshot.wifi.radio_on;
                        let toggle_r = RectF::new(
                            w - pad - 62.0 * s + slide_dx,
                            pad - 4.0,
                            62.0 * s,
                            26.0 * s,
                        );
                        let thov = hover_idx == Some(zones.len());
                        draw_glass_card(
                            &renderer,
                            toggle_r,
                            8.0 * s,
                            thov,
                            wifi_is_on,
                            &pal,
                        );
                        renderer.draw_text(
                            if wifi_is_on { "On" } else { "Off" },
                            toggle_r,
                            11.5 * s,
                            FontKind::SemiBold,
                            Align::Center,
                            pal.text,
                            false,
                        );
                        zones.push(HitZone {
                            rect: toggle_r,
                            action: FlyoutAction::ToggleWifiRadio,
                        });

                        let ref_r = RectF::new(
                            toggle_r.x - 32.0 * s,
                            pad - 4.0,
                            26.0 * s,
                            26.0 * s,
                        );
                        let rhov = hover_idx == Some(zones.len());
                        draw_glass_card(&renderer, ref_r, 8.0 * s, rhov, false, &pal);
                        renderer.draw_text(
                            "\u{E72C}",
                            ref_r,
                            12.0 * s,
                            FontKind::Glyph,
                            Align::Center,
                            if loading_wifi { pal.accent } else { pal.text },
                            false,
                        );
                        zones.push(HitZone {
                            rect: ref_r,
                            action: FlyoutAction::RefreshWifiNetworks,
                        });

                        // 2-segment tab bar: Available / Saved
                        let tab_y = pad + 32.0 * s;
                        let tab_h = 26.0 * s;
                        let tab_gap = 6.0 * s;
                        let tab_w = ((w - pad * 2.0 - tab_gap) * 0.5).floor();
                        let avail_nets =
                            filter_wifi_networks_for_tab(&wifi_networks, false, wifi_location_blocked);
                        let saved_nets =
                            filter_wifi_networks_for_tab(&wifi_networks, true, wifi_location_blocked);
                        let avail_lbl = if !wifi_location_blocked && !avail_nets.is_empty() {
                            format!("Available ({})", avail_nets.len())
                        } else {
                            "Available".to_string()
                        };
                        let saved_lbl = if !saved_nets.is_empty() {
                            format!("Saved ({})", saved_nets.len())
                        } else {
                            "Saved".to_string()
                        };
                        for (i, (tab, lbl)) in [
                            (WifiTab::Available, avail_lbl.as_str()),
                            (WifiTab::Saved, saved_lbl.as_str()),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let tr = RectF::new(
                                pad + slide_dx + i as f32 * (tab_w + tab_gap),
                                tab_y,
                                tab_w,
                                tab_h,
                            );
                            let active = wifi_tab == tab;
                            let hov = hover_idx == Some(zones.len());
                            draw_glass_card(&renderer, tr, 8.0 * s, hov, active, &pal);
                            renderer.draw_text(
                                lbl,
                                tr,
                                11.0 * s,
                                if active {
                                    FontKind::SemiBold
                                } else {
                                    FontKind::Medium
                                },
                                Align::Center,
                                if active { pal.text } else { pal.muted },
                                false,
                            );
                            zones.push(HitZone {
                                rect: tr,
                                action: FlyoutAction::SelectWifiTab(tab),
                            });
                        }

                        let visible_nets = if wifi_tab == WifiTab::Saved {
                            &saved_nets
                        } else {
                            &avail_nets
                        };
                        let show_loc_notice =
                            wifi_tab == WifiTab::Available && wifi_location_blocked;
                        let notice_h = 84.0 * s;

                        let footer_h = 30.0 * s;
                        let vp_top = tab_y + tab_h + 8.0 * s;
                        let vp = RectF::new(
                            pad,
                            vp_top,
                            w - pad * 2.0,
                            (h - pad - footer_h - 6.0 * s - vp_top).max(24.0),
                        );
                        scroll_viewport = vp;
                        let step_h = 50.0 * s;
                        let mut content_h = if visible_nets.is_empty() {
                            0.0
                        } else {
                            visible_nets.len() as f32 * step_h - 6.0 * s
                        };
                        if show_loc_notice {
                            if content_h > 0.0 {
                                content_h += 8.0 * s;
                            }
                            content_h += notice_h;
                        }
                        scroll_content_h = content_h;
                        scroll_max = (content_h - vp.h).max(0.0);
                        let eff_scroll = anim_scroll_y.clamp(0.0, scroll_max);
                        let row_w = if scroll_max > 0.0 {
                            vp.w - 8.0 * s
                        } else {
                            vp.w
                        };

                        renderer.push_clip(vp);
                        if !wifi_is_on && visible_nets.is_empty() && !show_loc_notice {
                            renderer.draw_text(
                                "Wi-Fi is turned off",
                                RectF::new(vp.x + slide_dx, vp.y + 18.0 * s, vp.w, 36.0 * s),
                                12.0 * s,
                                FontKind::Regular,
                                Align::Center,
                                pal.muted,
                                false,
                            );
                        } else if loading_wifi && visible_nets.is_empty() && !show_loc_notice {
                            renderer.draw_text(
                                "Scanning Wi-Fi networks…",
                                RectF::new(vp.x + slide_dx, vp.y + 18.0 * s, vp.w, 36.0 * s),
                                12.0 * s,
                                FontKind::Regular,
                                Align::Center,
                                pal.muted,
                                false,
                            );
                        } else if visible_nets.is_empty() && !show_loc_notice {
                            let empty_msg = if wifi_tab == WifiTab::Saved {
                                if wifi_location_blocked {
                                    "No saved Wi-Fi networks found"
                                } else {
                                    "No saved networks currently in range"
                                }
                            } else {
                                "No nearby Wi-Fi networks found"
                            };
                            renderer.draw_text(
                                empty_msg,
                                RectF::new(vp.x + slide_dx, vp.y + 16.0 * s, vp.w, 44.0 * s),
                                12.0 * s,
                                FontKind::Regular,
                                Align::Center,
                                pal.muted,
                                false,
                            );
                        } else {
                            let mut ry = vp.y - eff_scroll;
                            for net in visible_nets {
                                let row_r = RectF::new(vp.x + slide_dx, ry, row_w, 44.0 * s);
                                if ry + 44.0 * s >= vp.y && ry <= vp.y + vp.h {
                                    let hov = hover_idx == Some(zones.len());
                                    draw_glass_card(
                                        &renderer,
                                        row_r,
                                        10.0 * s,
                                        hov,
                                        net.connected,
                                        &pal,
                                    );
                                    let (w_glyph, w_color) = if !net.in_range {
                                        ("\u{E701}", pal.muted)
                                    } else if net.signal_quality >= 75 {
                                        ("\u{E701}", if net.connected { pal.accent } else { pal.text })
                                    } else if net.signal_quality >= 40 {
                                        ("\u{E874}", if net.connected { pal.accent } else { pal.text })
                                    } else {
                                        ("\u{E873}", if net.connected { pal.accent } else { pal.text })
                                    };
                                    renderer.draw_text(
                                        w_glyph,
                                        RectF::new(row_r.x + 10.0 * s, ry, 24.0 * s, 44.0 * s),
                                        15.0 * s,
                                        FontKind::Glyph,
                                        Align::Center,
                                        w_color,
                                        false,
                                    );
                                    renderer.draw_text(
                                        &net.ssid,
                                        RectF::new(
                                            row_r.x + 42.0 * s,
                                            ry + 4.0 * s,
                                            row_r.w - 110.0 * s,
                                            20.0 * s,
                                        ),
                                        12.5 * s,
                                        FontKind::SemiBold,
                                        Align::Left,
                                        pal.text,
                                        true,
                                    );
                                    let sub = if net.connected {
                                        if net.signal_quality > 0 {
                                            format!("Connected · {}%", net.signal_quality)
                                        } else {
                                            "Connected".to_string()
                                        }
                                    } else if !net.in_range {
                                        "Saved profile".to_string()
                                    } else if wifi_tab == WifiTab::Saved {
                                        format!("Available · {}%", net.signal_quality)
                                    } else if net.has_profile {
                                        format!("Saved · {}%", net.signal_quality)
                                    } else if net.secured {
                                        format!("Secured · {}%", net.signal_quality)
                                    } else {
                                        format!("Open · {}%", net.signal_quality)
                                    };
                                    renderer.draw_text(
                                        &sub,
                                        RectF::new(
                                            row_r.x + 42.0 * s,
                                            ry + 23.0 * s,
                                            row_r.w - 110.0 * s,
                                            16.0 * s,
                                        ),
                                        10.5 * s,
                                        FontKind::Regular,
                                        Align::Left,
                                        if net.connected { pal.accent } else { pal.muted },
                                        true,
                                    );
                                    let act_lbl = if net.connected {
                                        "Disconnect"
                                    } else {
                                        "Connect"
                                    };
                                    renderer.draw_text(
                                        act_lbl,
                                        RectF::new(
                                            row_r.x + row_r.w - 76.0 * s,
                                            ry,
                                            66.0 * s,
                                            44.0 * s,
                                        ),
                                        11.0 * s,
                                        FontKind::Medium,
                                        Align::Right,
                                        if net.connected { pal.accent } else { pal.muted },
                                        false,
                                    );
                                    push_clipped_zone(
                                        &mut zones,
                                        vp,
                                        row_r,
                                        if net.connected {
                                            FlyoutAction::DisconnectWifi
                                        } else {
                                            FlyoutAction::ConnectWifi(net.ssid.clone())
                                        },
                                    );
                                }
                                ry += step_h;
                            }

                            if show_loc_notice {
                                if !visible_nets.is_empty() {
                                    ry += 2.0 * s;
                                }
                                let card_r = RectF::new(vp.x + slide_dx, ry, row_w, notice_h);
                                if ry + notice_h >= vp.y && ry <= vp.y + vp.h {
                                    draw_glass_card(&renderer, card_r, 10.0 * s, false, false, &pal);
                                    renderer.draw_text(
                                        "Nearby scan requires Location",
                                        RectF::new(
                                            card_r.x + 12.0 * s,
                                            card_r.y + 8.0 * s,
                                            card_r.w - 24.0 * s,
                                            17.0 * s,
                                        ),
                                        11.5 * s,
                                        FontKind::SemiBold,
                                        Align::Left,
                                        pal.text,
                                        true,
                                    );
                                    renderer.draw_text(
                                        "Windows 11 blocks live Wi-Fi scans while Location is off.",
                                        RectF::new(
                                            card_r.x + 12.0 * s,
                                            card_r.y + 25.0 * s,
                                            card_r.w - 24.0 * s,
                                            22.0 * s,
                                        ),
                                        10.0 * s,
                                        FontKind::Regular,
                                        Align::Left,
                                        pal.muted,
                                        false,
                                    );
                                    let btn_gap = 8.0 * s;
                                    let btn_w = ((card_r.w - 24.0 * s - btn_gap) * 0.5).floor();
                                    let btn_y = card_r.y + card_r.h - 32.0 * s;
                                    let btn_h = 24.0 * s;
                                    let loc_r = RectF::new(card_r.x + 12.0 * s, btn_y, btn_w, btn_h);
                                    let lhov = hover_idx == Some(zones.len());
                                    draw_glass_card(&renderer, loc_r, 7.0 * s, lhov, true, &pal);
                                    renderer.draw_text(
                                        "Enable Location",
                                        loc_r,
                                        10.5 * s,
                                        FontKind::SemiBold,
                                        Align::Center,
                                        pal.text,
                                        false,
                                    );
                                    push_clipped_zone(
                                        &mut zones,
                                        vp,
                                        loc_r,
                                        FlyoutAction::OpenLocationSettings,
                                    );

                                    let sav_r = RectF::new(
                                        loc_r.x + btn_w + btn_gap,
                                        btn_y,
                                        btn_w,
                                        btn_h,
                                    );
                                    let shov = hover_idx == Some(zones.len());
                                    draw_glass_card(&renderer, sav_r, 7.0 * s, shov, false, &pal);
                                    renderer.draw_text(
                                        "Saved tab",
                                        sav_r,
                                        10.5 * s,
                                        FontKind::Medium,
                                        Align::Center,
                                        pal.muted,
                                        false,
                                    );
                                    push_clipped_zone(
                                        &mut zones,
                                        vp,
                                        sav_r,
                                        FlyoutAction::SelectWifiTab(WifiTab::Saved),
                                    );
                                }
                            }
                        }
                        draw_scrollbar(&renderer, vp, content_h, eff_scroll, &pal, s);
                        renderer.pop_clip();

                        let foot_r = RectF::new(
                            pad + slide_dx,
                            h - pad - footer_h,
                            w - pad * 2.0,
                            footer_h,
                        );
                        let fhov = hover_idx == Some(zones.len());
                        draw_glass_card(&renderer, foot_r, 8.0 * s, fhov, false, &pal);
                        renderer.draw_text(
                            "More Wi-Fi settings",
                            RectF::new(foot_r.x + 10.0 * s, foot_r.y, foot_r.w - 34.0 * s, foot_r.h),
                            11.0 * s,
                            FontKind::Medium,
                            Align::Left,
                            pal.muted,
                            true,
                        );
                        renderer.draw_text(
                            "\u{E8A7}",
                            RectF::new(foot_r.x + foot_r.w - 26.0 * s, foot_r.y, 18.0 * s, foot_r.h),
                            11.0 * s,
                            FontKind::Glyph,
                            Align::Center,
                            pal.muted,
                            false,
                        );
                        zones.push(HitZone {
                            rect: foot_r,
                            action: FlyoutAction::OpenWifiSettings,
                        });
                    }
                    QuickSettingsPage::Bluetooth => {
                        draw_subpage_header(
                            &renderer,
                            "Bluetooth",
                            pad + slide_dx,
                            w,
                            s,
                            &pal,
                            hover_idx,
                            &mut zones,
                        );
                        let toggle_r = RectF::new(
                            w - pad - 62.0 * s + slide_dx,
                            pad - 4.0,
                            62.0 * s,
                            26.0 * s,
                        );
                        let thov = hover_idx == Some(zones.len());
                        draw_glass_card(
                            &renderer,
                            toggle_r,
                            8.0 * s,
                            thov,
                            snapshot.bluetooth_on,
                            &pal,
                        );
                        renderer.draw_text(
                            if snapshot.bluetooth_on { "On" } else { "Off" },
                            toggle_r,
                            11.5 * s,
                            FontKind::SemiBold,
                            Align::Center,
                            pal.text,
                            false,
                        );
                        zones.push(HitZone {
                            rect: toggle_r,
                            action: FlyoutAction::ToggleBluetoothRadio,
                        });

                        let ref_r = RectF::new(
                            toggle_r.x - 32.0 * s,
                            pad - 4.0,
                            26.0 * s,
                            26.0 * s,
                        );
                        let rhov = hover_idx == Some(zones.len());
                        draw_glass_card(&renderer, ref_r, 8.0 * s, rhov, false, &pal);
                        renderer.draw_text(
                            "\u{E72C}",
                            ref_r,
                            12.0 * s,
                            FontKind::Glyph,
                            Align::Center,
                            if loading_bluetooth { pal.accent } else { pal.text },
                            false,
                        );
                        zones.push(HitZone {
                            rect: ref_r,
                            action: FlyoutAction::RefreshBluetoothDevices,
                        });

                        let footer_h = 30.0 * s;
                        let vp = RectF::new(
                            pad,
                            pad + 34.0 * s,
                            w - pad * 2.0,
                            (h - pad * 2.0 - 34.0 * s - footer_h - 6.0 * s).max(24.0),
                        );
                        scroll_viewport = vp;
                        let step_h = 50.0 * s;
                        let content_h = if !snapshot.bluetooth_on || bluetooth_devices.is_empty() {
                            0.0
                        } else {
                            bluetooth_devices.len() as f32 * step_h - 6.0 * s
                        };
                        scroll_content_h = content_h;
                        scroll_max = (content_h - vp.h).max(0.0);
                        let eff_scroll = anim_scroll_y.clamp(0.0, scroll_max);

                        renderer.push_clip(vp);
                        if !snapshot.bluetooth_on {
                            renderer.draw_text(
                                "Bluetooth is turned off",
                                RectF::new(vp.x + slide_dx, vp.y + 18.0 * s, vp.w, 36.0 * s),
                                12.0 * s,
                                FontKind::Regular,
                                Align::Center,
                                pal.muted,
                                false,
                            );
                        } else if loading_bluetooth && bluetooth_devices.is_empty() {
                            renderer.draw_text(
                                "Loading Bluetooth devices…",
                                RectF::new(vp.x + slide_dx, vp.y + 18.0 * s, vp.w, 36.0 * s),
                                12.0 * s,
                                FontKind::Regular,
                                Align::Center,
                                pal.muted,
                                false,
                            );
                        } else if bluetooth_devices.is_empty() {
                            renderer.draw_text(
                                "No paired Bluetooth devices found",
                                RectF::new(vp.x + slide_dx, vp.y + 16.0 * s, vp.w, 44.0 * s),
                                12.0 * s,
                                FontKind::Regular,
                                Align::Center,
                                pal.muted,
                                false,
                            );
                        } else {
                            let row_w = if scroll_max > 0.0 {
                                vp.w - 8.0 * s
                            } else {
                                vp.w
                            };
                            let mut ry = vp.y - eff_scroll;
                            for dev in &bluetooth_devices {
                                let row_r = RectF::new(vp.x + slide_dx, ry, row_w, 44.0 * s);
                                if ry + 44.0 * s >= vp.y && ry <= vp.y + vp.h {
                                    let is_busy = busy_bt_address == Some(dev.address);
                                    let hov = hover_idx == Some(zones.len());
                                    draw_glass_card(
                                        &renderer,
                                        row_r,
                                        10.0 * s,
                                        hov,
                                        dev.connected,
                                        &pal,
                                    );
                                    renderer.draw_text(
                                        bt_device_glyph(dev.category),
                                        RectF::new(row_r.x + 10.0 * s, ry, 24.0 * s, 44.0 * s),
                                        15.0 * s,
                                        FontKind::Glyph,
                                        Align::Center,
                                        if dev.connected { pal.accent } else { pal.text },
                                        false,
                                    );
                                    renderer.draw_text(
                                        &dev.name,
                                        RectF::new(
                                            row_r.x + 42.0 * s,
                                            ry + 4.0 * s,
                                            row_r.w - 114.0 * s,
                                            20.0 * s,
                                        ),
                                        12.5 * s,
                                        FontKind::SemiBold,
                                        Align::Left,
                                        pal.text,
                                        true,
                                    );
                                    let sub = if is_busy {
                                        if dev.connected {
                                            "Disconnecting…".to_string()
                                        } else {
                                            "Connecting…".to_string()
                                        }
                                    } else if dev.connected {
                                        match dev.battery_pct {
                                            Some(p) => format!("Connected · {}%", p),
                                            None => "Connected".to_string(),
                                        }
                                    } else {
                                        "Paired".to_string()
                                    };
                                    renderer.draw_text(
                                        &sub,
                                        RectF::new(
                                            row_r.x + 42.0 * s,
                                            ry + 23.0 * s,
                                            row_r.w - 114.0 * s,
                                            16.0 * s,
                                        ),
                                        10.5 * s,
                                        FontKind::Regular,
                                        Align::Left,
                                        if dev.connected { pal.accent } else { pal.muted },
                                        true,
                                    );
                                    let act_lbl = if is_busy {
                                        "…"
                                    } else if dev.connected {
                                        if dev.audio_capable {
                                            "Disconnect"
                                        } else {
                                            "Manage"
                                        }
                                    } else if dev.audio_capable {
                                        "Connect"
                                    } else {
                                        "Settings"
                                    };
                                    renderer.draw_text(
                                        act_lbl,
                                        RectF::new(
                                            row_r.x + row_r.w - 78.0 * s,
                                            ry,
                                            68.0 * s,
                                            44.0 * s,
                                        ),
                                        11.0 * s,
                                        FontKind::Medium,
                                        Align::Right,
                                        if dev.connected { pal.accent } else { pal.muted },
                                        false,
                                    );
                                    let act = if dev.audio_capable {
                                        FlyoutAction::ToggleBluetoothDevice {
                                            address: dev.address,
                                            connect: !dev.connected,
                                        }
                                    } else {
                                        FlyoutAction::OpenBluetoothSettings
                                    };
                                    push_clipped_zone(&mut zones, vp, row_r, act);
                                }
                                ry += step_h;
                            }
                        }
                        draw_scrollbar(&renderer, vp, content_h, eff_scroll, &pal, s);
                        renderer.pop_clip();

                        let foot_r = RectF::new(
                            pad + slide_dx,
                            h - pad - footer_h,
                            w - pad * 2.0,
                            footer_h,
                        );
                        let fhov = hover_idx == Some(zones.len());
                        draw_glass_card(&renderer, foot_r, 8.0 * s, fhov, false, &pal);
                        renderer.draw_text(
                            "More Bluetooth settings",
                            RectF::new(foot_r.x + 10.0 * s, foot_r.y, foot_r.w - 34.0 * s, foot_r.h),
                            11.0 * s,
                            FontKind::Medium,
                            Align::Left,
                            pal.muted,
                            true,
                        );
                        renderer.draw_text(
                            "\u{E8A7}",
                            RectF::new(foot_r.x + foot_r.w - 26.0 * s, foot_r.y, 18.0 * s, foot_r.h),
                            11.0 * s,
                            FontKind::Glyph,
                            Align::Center,
                            pal.muted,
                            false,
                        );
                        zones.push(HitZone {
                            rect: foot_r,
                            action: FlyoutAction::OpenBluetoothSettings,
                        });
                    }
                    QuickSettingsPage::Themes => {
                        draw_subpage_header(
                            &renderer,
                            "Win-Lite Themes",
                            pad + slide_dx,
                            w,
                            s,
                            &pal,
                            hover_idx,
                            &mut zones,
                        );
                        let vp = RectF::new(
                            pad,
                            pad + 36.0 * s,
                            w - pad * 2.0,
                            (h - pad * 2.0 - 36.0 * s).max(24.0),
                        );
                        scroll_viewport = vp;
                        let gap = 8.0 * s;
                        let card_h = 56.0 * s;
                        let rows = (ThemePreset::ALL.len() + 1) / 2;
                        let content_h = rows as f32 * (card_h + gap) - gap;
                        scroll_content_h = content_h;
                        scroll_max = (content_h - vp.h).max(0.0);
                        let eff_scroll = anim_scroll_y.clamp(0.0, scroll_max);
                        let usable_w = if scroll_max > 0.0 {
                            vp.w - 8.0 * s
                        } else {
                            vp.w
                        };
                        let card_w = ((usable_w - gap) * 0.5).floor();

                        renderer.push_clip(vp);
                        for (idx, &preset) in ThemePreset::ALL.iter().enumerate() {
                            let col = idx % 2;
                            let row = idx / 2;
                            let cx = vp.x + slide_dx + col as f32 * (card_w + gap);
                            let cy = vp.y - eff_scroll + row as f32 * (card_h + gap);
                            if cy + card_h < vp.y || cy > vp.y + vp.h {
                                continue;
                            }
                            let r = RectF::new(cx, cy, card_w, card_h);
                            let is_cur = preset == active_preset;
                            let hov = hover_idx == Some(zones.len());
                            draw_glass_card(&renderer, r, 10.0 * s, hov, is_cur, &pal);
                            let preview_pal = TaskbarPalette::from_preset(
                                preset,
                                base_pal.mode,
                                rust_taskbar::theme::DEFAULT_ACCENT_RGB,
                            );
                            renderer.fill_circle(
                                cx + 20.0 * s,
                                cy + card_h * 0.5,
                                9.0 * s,
                                preview_pal.accent.with_alpha(anim_open),
                            );
                            renderer.draw_text(
                                preset.label(),
                                RectF::new(cx + 36.0 * s, cy, card_w - 44.0 * s, card_h),
                                12.0 * s,
                                if is_cur {
                                    FontKind::SemiBold
                                } else {
                                    FontKind::Medium
                                },
                                Align::Left,
                                pal.text,
                                true,
                            );
                            push_clipped_zone(
                                &mut zones,
                                vp,
                                r,
                                FlyoutAction::SelectThemePreset(preset),
                            );
                        }
                        draw_scrollbar(&renderer, vp, content_h, eff_scroll, &pal, s);
                        renderer.pop_clip();
                    }
                    QuickSettingsPage::Project => {
                        draw_subpage_header(
                            &renderer,
                            "Project Display",
                            pad + slide_dx,
                            w,
                            s,
                            &pal,
                            hover_idx,
                            &mut zones,
                        );
                        let items_p = [
                            (
                                "\u{E7F4}",
                                "PC screen only",
                                "Show only on primary display",
                                DisplayTopology::Internal,
                            ),
                            (
                                "\u{E7F3}",
                                "Duplicate",
                                "Mirror primary screen across displays",
                                DisplayTopology::Clone,
                            ),
                            (
                                "\u{EA69}",
                                "Extend",
                                "Span desktop across all displays",
                                DisplayTopology::Extend,
                            ),
                            (
                                "\u{E977}",
                                "Second screen only",
                                "Use external display only",
                                DisplayTopology::External,
                            ),
                        ];
                        let mut ry = pad + 40.0 * s;
                        for (glyph, title, desc, topo) in items_p {
                            let r = RectF::new(pad + slide_dx, ry, w - pad * 2.0, 56.0 * s);
                            let hov = hover_idx == Some(zones.len());
                            draw_glass_card(&renderer, r, 10.0 * s, hov, false, &pal);
                            renderer.draw_text(
                                glyph,
                                RectF::new(r.x + 12.0 * s, ry, 28.0 * s, 56.0 * s),
                                17.0 * s,
                                FontKind::Glyph,
                                Align::Center,
                                pal.accent,
                                false,
                            );
                            renderer.draw_text(
                                title,
                                RectF::new(r.x + 48.0 * s, ry + 8.0 * s, r.w - 58.0 * s, 20.0 * s),
                                13.0 * s,
                                FontKind::SemiBold,
                                Align::Left,
                                pal.text,
                                true,
                            );
                            renderer.draw_text(
                                desc,
                                RectF::new(r.x + 48.0 * s, ry + 29.0 * s, r.w - 58.0 * s, 18.0 * s),
                                11.0 * s,
                                FontKind::Regular,
                                Align::Left,
                                pal.muted,
                                true,
                            );
                            zones.push(HitZone {
                                rect: r,
                                action: FlyoutAction::ApplyDisplayTopology(topo),
                            });
                            ry += 64.0 * s;
                        }
                    }
                    QuickSettingsPage::Audio => {
                        draw_subpage_header(
                            &renderer,
                            "App Volume Mixer",
                            pad + slide_dx,
                            w,
                            s,
                            &pal,
                            hover_idx,
                            &mut zones,
                        );
                        let vp = RectF::new(
                            pad,
                            pad + 36.0 * s,
                            w - pad * 2.0,
                            (h - pad * 2.0 - 36.0 * s).max(24.0),
                        );
                        scroll_viewport = vp;
                        let row_h = 56.0 * s;
                        let gap = 8.0 * s;
                        let content_h = if audio_sessions.is_empty() {
                            0.0
                        } else {
                            audio_sessions.len() as f32 * (row_h + gap) - gap
                        };
                        scroll_content_h = content_h;
                        scroll_max = (content_h - vp.h).max(0.0);
                        let eff_scroll = anim_scroll_y.clamp(0.0, scroll_max);

                        renderer.push_clip(vp);
                        if loading_audio && audio_sessions.is_empty() {
                            renderer.draw_text(
                                "Loading audio sessions…",
                                RectF::new(vp.x + slide_dx, vp.y + 20.0 * s, vp.w, 40.0 * s),
                                12.0 * s,
                                FontKind::Regular,
                                Align::Center,
                                pal.muted,
                                false,
                            );
                        } else if audio_sessions.is_empty() {
                            renderer.draw_text(
                                "No active per-app audio streams right now",
                                RectF::new(vp.x + slide_dx, vp.y + 20.0 * s, vp.w, 40.0 * s),
                                12.0 * s,
                                FontKind::Regular,
                                Align::Center,
                                pal.muted,
                                false,
                            );
                        } else {
                            let card_w = if scroll_max > 0.0 {
                                vp.w - 8.0 * s
                            } else {
                                vp.w
                            };
                            let mut ry = vp.y - eff_scroll;
                            for sess in &audio_sessions {
                                let card_r = RectF::new(vp.x + slide_dx, ry, card_w, row_h);
                                if ry + row_h >= vp.y && ry <= vp.y + vp.h {
                                    draw_glass_card(&renderer, card_r, 10.0 * s, false, false, &pal);
                                    renderer.draw_text(
                                        &sess.name,
                                        RectF::new(
                                            card_r.x + 12.0 * s,
                                            ry + 5.0 * s,
                                            card_r.w - 64.0 * s,
                                            18.0 * s,
                                        ),
                                        12.0 * s,
                                        FontKind::SemiBold,
                                        Align::Left,
                                        pal.text,
                                        true,
                                    );
                                    renderer.draw_text(
                                        &format!("{}%", sess.volume_pct),
                                        RectF::new(
                                            card_r.x + card_r.w - 50.0 * s,
                                            ry + 5.0 * s,
                                            38.0 * s,
                                            18.0 * s,
                                        ),
                                        11.5 * s,
                                        FontKind::Medium,
                                        Align::Right,
                                        pal.muted,
                                        false,
                                    );

                                    let mute_r = RectF::new(
                                        card_r.x + 8.0 * s,
                                        ry + 24.0 * s,
                                        28.0 * s,
                                        26.0 * s,
                                    );
                                    let mute_hov = hover_idx == Some(zones.len());
                                    if mute_hov {
                                        draw_glass_card(
                                            &renderer, mute_r, 6.0 * s, true, false, &pal,
                                        );
                                    }
                                    let g_txt = if sess.muted || sess.volume_pct == 0 {
                                        "\u{E74F}"
                                    } else {
                                        "\u{E767}"
                                    };
                                    renderer.draw_text(
                                        g_txt,
                                        mute_r,
                                        13.5 * s,
                                        FontKind::Glyph,
                                        Align::Center,
                                        pal.text,
                                        false,
                                    );
                                    push_clipped_zone(
                                        &mut zones,
                                        vp,
                                        mute_r,
                                        FlyoutAction::ToggleAppSessionMute(sess.pid),
                                    );

                                    let sl_r = RectF::new(
                                        card_r.x + 42.0 * s,
                                        ry + 23.0 * s,
                                        card_r.w - 56.0 * s,
                                        28.0 * s,
                                    );
                                    let ks = if dragging_slider == DragSlider::AppSession(sess.pid) {
                                        anim_knob_scale
                                    } else {
                                        1.0
                                    };
                                    draw_slider(
                                        &renderer,
                                        sl_r,
                                        sess.volume_pct as f32 / 100.0,
                                        ks,
                                        &pal,
                                        s,
                                    );
                                    if let Some(clipped) = intersect_rect(sl_r, vp) {
                                        app_slider_rects.push((sess.pid, sl_r));
                                        zones.push(HitZone {
                                            rect: clipped,
                                            action: FlyoutAction::AppSessionSlider(sess.pid),
                                        });
                                    }
                                }
                                ry += row_h + gap;
                            }
                        }
                        draw_scrollbar(&renderer, vp, content_h, eff_scroll, &pal, s);
                        renderer.pop_clip();
                    }
                }
                renderer.pop_clip();
            }
            FlyoutKind::Calendar => {
                // Windows 11-style Dual-Card Layout:
                // 1) Top Card: Notifications (~356 x 236 DIP)
                // 2) 10 DIP transparent gap
                // 3) Bottom Card: Collapsible Calendar & Focus (~356 x 382 expanded / 52 collapsed)
                let notif_h = CAL_NOTIF_H_DIP * s;
                let gap = CAL_GAP_DIP * s;
                let notif_card = RectF::new(0.5, 0.5, w - 1.0, notif_h - 1.0);

                // Outer full-window panel is skipped for Calendar so the 10 DIP gap between the
                // Notifications and Calendar cards stays distinct (and truly transparent on ClearGlass).
                renderer.draw_liquid_glass_panel(
                    notif_card,
                    14.0 * s,
                    pal.flyout_top,
                    pal.flyout_bot,
                    pal.sheen_top,
                    pal.rim_top,
                    pal.rim_mid,
                    pal.rim_bot,
                );

                // Notifications header
                let hdr_y = 12.0 * s;
                let hdr_h = 28.0 * s;
                renderer.draw_text(
                    "Notifications",
                    RectF::new(pad, hdr_y, 140.0 * s, hdr_h),
                    13.5 * s,
                    FontKind::SemiBold,
                    Align::Left,
                    pal.text,
                    true,
                );

                // DND toggle button top-right
                let dnd_w = 32.0 * s;
                let dnd_r = RectF::new(w - pad - dnd_w, hdr_y, dnd_w, hdr_h);
                let dnd_hov = hover_idx == Some(zones.len());
                if dnd_enabled {
                    renderer.draw_liquid_glass_panel(
                        dnd_r,
                        8.0 * s,
                        pal.accent,
                        pal.accent_deep,
                        pal.sheen_top.with_alpha(pal.sheen_top.a * 0.24),
                        pal.rim_top,
                        pal.rim_mid,
                        pal.rim_bot,
                    );
                } else {
                    draw_glass_card(&renderer, dnd_r, 8.0 * s, dnd_hov, false, &pal);
                }
                renderer.draw_text(
                    if dnd_enabled { "\u{EA8F}" } else { "\u{E7ED}" },
                    dnd_r,
                    13.5 * s,
                    FontKind::Glyph,
                    Align::Center,
                    if dnd_enabled {
                        pal.accent_text
                    } else {
                        pal.muted
                    },
                    false,
                );
                zones.push(HitZone {
                    rect: dnd_r,
                    action: FlyoutAction::ToggleDnd,
                });

                // Clear all pill button (only when notifications exist)
                if !notifications.is_empty() {
                    let clr_w = 62.0 * s;
                    let clr_r = RectF::new(dnd_r.x - clr_w - 6.0 * s, hdr_y + 1.0 * s, clr_w, hdr_h - 2.0 * s);
                    let clr_hov = hover_idx == Some(zones.len());
                    draw_glass_card(&renderer, clr_r, 8.0 * s, clr_hov, false, &pal);
                    renderer.draw_text(
                        "Clear all",
                        clr_r,
                        11.0 * s,
                        FontKind::Medium,
                        Align::Center,
                        pal.text,
                        false,
                    );
                    zones.push(HitZone {
                        rect: clr_r,
                        action: FlyoutAction::ClearNotifications,
                    });
                }

                // Notifications body (scrollable)
                let vp = RectF::new(pad, hdr_y + hdr_h + 6.0 * s, w - pad * 2.0, notif_h - (hdr_y + hdr_h + 16.0 * s));
                scroll_viewport = vp;
                let n_card_h = 68.0 * s;
                let n_gap = 6.0 * s;
                let content_h = if notifications.is_empty() {
                    0.0
                } else {
                    notifications.len() as f32 * (n_card_h + n_gap) - n_gap
                };
                scroll_content_h = content_h;
                scroll_max = (content_h - vp.h).max(0.0);
                let eff_scroll = anim_scroll_y.clamp(0.0, scroll_max);

                renderer.push_clip(vp);
                if notifications.is_empty() {
                    renderer.draw_text(
                        if dnd_enabled {
                            "Do not disturb is on"
                        } else {
                            "No new notifications"
                        },
                        RectF::new(vp.x, vp.y + (vp.h - 24.0 * s) * 0.5, vp.w, 24.0 * s),
                        12.0 * s,
                        FontKind::Regular,
                        Align::Center,
                        pal.muted,
                        false,
                    );
                } else {
                    let row_w = if scroll_max > 0.0 {
                        vp.w - 8.0 * s
                    } else {
                        vp.w
                    };
                    let mut ry = vp.y - eff_scroll;
                    for n in &notifications {
                        if ry + n_card_h >= vp.y && ry <= vp.y + vp.h {
                            let cr = RectF::new(vp.x, ry, row_w, n_card_h);
                            let card_zone_idx = zones.len();
                            let card_hov = hover_idx == Some(card_zone_idx);
                            draw_glass_card(&renderer, cr, 10.0 * s, card_hov, false, &pal);
                            push_clipped_zone(
                                &mut zones,
                                vp,
                                cr,
                                FlyoutAction::FocusNotificationApp(n.app_name.clone()),
                            );

                            // App name + time + dismiss ×
                            let dis_r = RectF::new(
                                cr.x + cr.w - 24.0 * s,
                                cr.y + 5.0 * s,
                                18.0 * s,
                                18.0 * s,
                            );
                            let dis_hov = hover_idx == Some(zones.len());
                            if dis_hov {
                                renderer.fill_rounded_rect(dis_r, 5.0 * s, pal.danger);
                            }
                            renderer.draw_text(
                                "×",
                                dis_r,
                                12.5 * s,
                                FontKind::SemiBold,
                                Align::Center,
                                if dis_hov { pal.accent_text } else { pal.muted },
                                false,
                            );
                            push_clipped_zone(
                                &mut zones,
                                vp,
                                dis_r,
                                FlyoutAction::DismissNotification {
                                    id: n.id,
                                    winrt_id: n.winrt_id,
                                },
                            );

                            renderer.draw_text(
                                &n.app_name,
                                RectF::new(cr.x + 10.0 * s, cr.y + 5.0 * s, cr.w - 94.0 * s, 16.0 * s),
                                10.5 * s,
                                FontKind::Medium,
                                Align::Left,
                                pal.muted,
                                true,
                            );
                            renderer.draw_text(
                                &n.time_label,
                                RectF::new(cr.x + cr.w - 82.0 * s, cr.y + 5.0 * s, 54.0 * s, 16.0 * s),
                                10.0 * s,
                                FontKind::Regular,
                                Align::Right,
                                pal.muted,
                                false,
                            );
                            renderer.draw_text(
                                &n.title,
                                RectF::new(cr.x + 10.0 * s, cr.y + 22.0 * s, cr.w - 20.0 * s, 18.0 * s),
                                12.0 * s,
                                FontKind::SemiBold,
                                Align::Left,
                                pal.text,
                                true,
                            );
                            if !n.body.is_empty() {
                                renderer.draw_text_multiline(
                                    &n.body,
                                    RectF::new(cr.x + 10.0 * s, cr.y + 39.0 * s, cr.w - 20.0 * s, 26.0 * s),
                                    10.8 * s,
                                    FontKind::Regular,
                                    pal.muted,
                                );
                            }
                        }
                        ry += n_card_h + n_gap;
                    }
                }
                draw_scrollbar(&renderer, vp, content_h, eff_scroll, &pal, s);
                renderer.pop_clip();

                // Bottom Card: Collapsible Calendar & Focus
                let cal_y = notif_h + gap;
                let cal_h = (h - cal_y - 0.5).max(CAL_CARD_COLLAPSED_DIP * s - 1.0);
                let cal_card = RectF::new(0.5, cal_y, w - 1.0, cal_h);
                renderer.draw_liquid_glass_panel(
                    cal_card,
                    14.0 * s,
                    pal.flyout_top,
                    pal.flyout_bot,
                    pal.sheen_top,
                    pal.rim_top,
                    pal.rim_mid,
                    pal.rim_bot,
                );

                let lt = unsafe { GetLocalTime() };
                let today = (lt.wYear as i32, lt.wMonth as u32, lt.wDay as u32);
                let dow = day_of_week(today.0, today.1, today.2);
                let date_str = format!(
                    "{}, {} {}",
                    weekday_name(dow),
                    month_name(today.1),
                    today.2
                );

                let cal_hdr_y = cal_y + 10.0 * s;
                let cal_hdr_h = 32.0 * s;
                let date_btn_r = RectF::new(pad, cal_hdr_y, w - pad * 2.0 - 40.0 * s, cal_hdr_h);
                let date_hov = hover_idx == Some(zones.len());
                renderer.draw_text(
                    &date_str,
                    date_btn_r,
                    13.5 * s,
                    FontKind::SemiBold,
                    Align::Left,
                    if date_hov { pal.accent } else { pal.text },
                    true,
                );
                zones.push(HitZone {
                    rect: date_btn_r,
                    action: FlyoutAction::CalToday,
                });

                let chev_sz = 28.0 * s;
                let chev_r = RectF::new(
                    w - pad - chev_sz,
                    cal_hdr_y + (cal_hdr_h - chev_sz) * 0.5,
                    chev_sz,
                    chev_sz,
                );
                let chev_hov = hover_idx == Some(zones.len());
                draw_glass_card(&renderer, chev_r, 8.0 * s, chev_hov, false, &pal);
                renderer.draw_text(
                    if cal_collapsed { "\u{E70E}" } else { "\u{E70D}" },
                    chev_r,
                    11.0 * s,
                    FontKind::Glyph,
                    Align::Center,
                    pal.text,
                    false,
                );
                zones.push(HitZone {
                    rect: chev_r,
                    action: FlyoutAction::CalToggleCollapse,
                });

                if anim_cal_expand > 0.04 {
                    let body_pal = fade_palette(&pal, anim_cal_expand);
                    let body_clip = RectF::new(
                        1.0,
                        cal_y + 44.0 * s,
                        (w - 2.0).max(1.0),
                        (cal_h - 46.0 * s).max(1.0),
                    );
                    renderer.push_clip(body_clip);

                    // Month row + ▲/▼ buttons
                    let nav_y = cal_y + 48.0 * s;
                    renderer.draw_text(
                        &format!("{} {}", month_name(cal_month), cal_year),
                        RectF::new(pad, nav_y, 200.0 * s, 28.0 * s),
                        14.0 * s,
                        FontKind::SemiBold,
                        Align::Left,
                        body_pal.text,
                        true,
                    );

                    let btn_sz = 26.0 * s;
                    let prev_r = RectF::new(w - pad - btn_sz * 2.0 - 6.0 * s, nav_y, btn_sz, btn_sz);
                    let next_r = RectF::new(w - pad - btn_sz, nav_y, btn_sz, btn_sz);
                    for (r, glyph, act) in [
                        (prev_r, "\u{E70E}", FlyoutAction::CalPrevMonth),
                        (next_r, "\u{E70D}", FlyoutAction::CalNextMonth),
                    ] {
                        let hov = hover_idx == Some(zones.len());
                        draw_glass_card(&renderer, r, 7.0 * s, hov, false, &body_pal);
                        renderer.draw_text(
                            glyph,
                            r,
                            10.0 * s,
                            FontKind::Glyph,
                            Align::Center,
                            body_pal.text,
                            false,
                        );
                        push_clipped_zone(&mut zones, body_clip, r, act);
                    }

                    // Weekday headers + 7x6 Sunday-first grid
                    let cell_w = ((w - pad * 2.0) / 7.0).floor();
                    let wk_y = nav_y + 34.0 * s;
                    for (col, wd) in ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"].iter().enumerate() {
                        renderer.draw_text(
                            wd,
                            RectF::new(pad + col as f32 * cell_w, wk_y, cell_w, 20.0 * s),
                            11.5 * s,
                            FontKind::SemiBold,
                            Align::Center,
                            body_pal.muted,
                            false,
                        );
                    }

                    let grid = build_month_grid(cal_year, cal_month, today);
                    let grid_y = wk_y + 24.0 * s;
                    let cell_h = 33.0 * s;
                    cal_grid_rect = RectF::new(pad, grid_y, cell_w * 7.0, cell_h * 6.0);
                    for (idx, cell) in grid.iter().enumerate() {
                        let r = idx / 7;
                        let c = idx % 7;
                        let cx = pad + c as f32 * cell_w;
                        let cy = grid_y + r as f32 * cell_h;
                        let cr = RectF::new(cx, cy, cell_w, cell_h);
                        cal_cell_rects.push(cr);

                        let cx_mid = cx + cell_w * 0.5;
                        let cy_mid = cy + cell_h * 0.5;
                        let rad_c = (cell_h * 0.42).min(cell_w * 0.42);
                        if cell.is_today {
                            renderer.fill_radial_glow(
                                cx_mid,
                                cy_mid,
                                rad_c * 1.55,
                                rad_c * 1.55,
                                body_pal.accent.with_alpha(body_pal.accent.a * 0.32),
                                body_pal.accent.with_alpha(0.0),
                            );
                            renderer.fill_circle(cx_mid, cy_mid, rad_c, body_pal.accent);
                        } else if cal_hover_cell == Some(idx) {
                            renderer.fill_circle(
                                cx_mid,
                                cy_mid,
                                rad_c,
                                body_pal.flyout_card_hover,
                            );
                        }
                        let fg = if cell.is_today {
                            body_pal.accent_text
                        } else if cell.in_current_month {
                            body_pal.text
                        } else {
                            body_pal.muted.with_alpha(body_pal.muted.a * 0.65)
                        };
                        renderer.draw_text(
                            &cell.day.to_string(),
                            cr,
                            12.0 * s,
                            if cell.is_today {
                                FontKind::SemiBold
                            } else {
                                FontKind::Regular
                            },
                            Align::Center,
                            fg,
                            false,
                        );
                    }

                    // Bottom Focus Bar inside Calendar card
                    let fbar_y = cal_y + CAL_CARD_EXPANDED_DIP * s - 56.0 * s;
                    renderer.draw_line(
                        pad,
                        fbar_y,
                        w - pad,
                        fbar_y,
                        body_pal.flyout_border,
                        1.0,
                    );

                    let session_active = focus_timer.running
                        || focus_timer.remaining_secs < focus_timer.preset_mins * 60
                        || focus_timer.completed;
                    let row_y = fbar_y + 13.0 * s;
                    let row_h = 30.0 * s;

                    if session_active {
                        // Slim progress bar right under hairline
                        let prog_r = RectF::new(pad, fbar_y + 4.0 * s, w - pad * 2.0, 3.0 * s);
                        renderer.fill_rounded_rect(prog_r, 1.5 * s, body_pal.slider_track);
                        let prog = focus_timer.progress();
                        let fill_w = (prog_r.w * prog).max(if prog > 0.0 { 3.0 * s } else { 0.0 });
                        if fill_w > 0.0 {
                            renderer.fill_rounded_rect(
                                RectF::new(prog_r.x, prog_r.y, fill_w, prog_r.h),
                                1.5 * s,
                                body_pal.accent,
                            );
                        }

                        renderer.draw_text(
                            &focus_timer.format_remaining(),
                            RectF::new(pad, row_y, 110.0 * s, row_h),
                            17.0 * s,
                            FontKind::Bold,
                            Align::Left,
                            if focus_timer.running {
                                body_pal.accent
                            } else {
                                body_pal.text
                            },
                            false,
                        );

                        let rst_w = 56.0 * s;
                        let rst_r = RectF::new(w - pad - rst_w, row_y, rst_w, row_h);
                        let rst_hov = hover_idx == Some(zones.len());
                        draw_glass_card(&renderer, rst_r, 8.0 * s, rst_hov, false, &body_pal);
                        renderer.draw_text(
                            "Reset",
                            rst_r,
                            11.5 * s,
                            FontKind::Medium,
                            Align::Center,
                            body_pal.text,
                            false,
                        );
                        push_clipped_zone(&mut zones, body_clip, rst_r, FlyoutAction::FocusReset);

                        let tog_w = 76.0 * s;
                        let tog_r = RectF::new(rst_r.x - tog_w - 6.0 * s, row_y, tog_w, row_h);
                        renderer.draw_liquid_glass_panel(
                            tog_r,
                            8.0 * s,
                            body_pal.accent,
                            body_pal.accent_deep,
                            body_pal.sheen_top.with_alpha(body_pal.sheen_top.a * 0.24),
                            body_pal.rim_top,
                            body_pal.rim_mid,
                            body_pal.rim_bot,
                        );
                        renderer.draw_text(
                            if focus_timer.running { "Pause" } else { "Resume" },
                            tog_r,
                            11.5 * s,
                            FontKind::SemiBold,
                            Align::Center,
                            body_pal.accent_text,
                            false,
                        );
                        push_clipped_zone(&mut zones, body_clip, tog_r, FlyoutAction::FocusToggle);
                    } else {
                        // [-]  30 mins  [+]   [▶ Focus]
                        let step_sz = 28.0 * s;
                        let minus_r = RectF::new(pad, row_y + 1.0 * s, step_sz, row_h - 2.0 * s);
                        let m_hov = hover_idx == Some(zones.len());
                        draw_glass_card(&renderer, minus_r, 7.0 * s, m_hov, false, &body_pal);
                        renderer.draw_text(
                            "-",
                            minus_r,
                            15.0 * s,
                            FontKind::SemiBold,
                            Align::Center,
                            body_pal.text,
                            false,
                        );
                        push_clipped_zone(
                            &mut zones,
                            body_clip,
                            minus_r,
                            FlyoutAction::FocusStepMins(-5),
                        );

                        let lbl_r = RectF::new(minus_r.x + step_sz + 4.0 * s, row_y, 70.0 * s, row_h);
                        renderer.draw_text(
                            &format!("{} mins", focus_timer.preset_mins),
                            lbl_r,
                            12.5 * s,
                            FontKind::SemiBold,
                            Align::Center,
                            body_pal.text,
                            false,
                        );

                        let plus_r = RectF::new(lbl_r.x + lbl_r.w + 4.0 * s, row_y + 1.0 * s, step_sz, row_h - 2.0 * s);
                        let p_hov = hover_idx == Some(zones.len());
                        draw_glass_card(&renderer, plus_r, 7.0 * s, p_hov, false, &body_pal);
                        renderer.draw_text(
                            "+",
                            plus_r,
                            14.0 * s,
                            FontKind::SemiBold,
                            Align::Center,
                            body_pal.text,
                            false,
                        );
                        push_clipped_zone(
                            &mut zones,
                            body_clip,
                            plus_r,
                            FlyoutAction::FocusStepMins(5),
                        );

                        let foc_w = 88.0 * s;
                        let foc_r = RectF::new(w - pad - foc_w, row_y, foc_w, row_h);
                        renderer.draw_liquid_glass_panel(
                            foc_r,
                            8.0 * s,
                            body_pal.accent,
                            body_pal.accent_deep,
                            body_pal.sheen_top.with_alpha(body_pal.sheen_top.a * 0.24),
                            body_pal.rim_top,
                            body_pal.rim_mid,
                            body_pal.rim_bot,
                        );
                        renderer.draw_text(
                            "\u{E768}",
                            RectF::new(foc_r.x + 12.0 * s, foc_r.y, 14.0 * s, foc_r.h),
                            10.0 * s,
                            FontKind::Glyph,
                            Align::Center,
                            body_pal.accent_text,
                            false,
                        );
                        renderer.draw_text(
                            "Focus",
                            RectF::new(foc_r.x + 26.0 * s, foc_r.y, foc_r.w - 34.0 * s, foc_r.h),
                            12.0 * s,
                            FontKind::SemiBold,
                            Align::Center,
                            body_pal.accent_text,
                            false,
                        );
                        push_clipped_zone(&mut zones, body_clip, foc_r, FlyoutAction::FocusToggle);
                    }

                    renderer.pop_clip();
                }
            }
            FlyoutKind::TaskView => {
                let desktops = &vd_snapshot.desktops;
                let d_count = desktops.len();
                let active_desk = desktops
                    .get(tv_selected_desktop)
                    .or_else(|| desktops.get(vd_snapshot.current_idx));
                let active_desk_id = active_desk.map(|d| d.id);
                let active_desk_name = active_desk.map(|d| d.name.as_str()).unwrap_or("Desktop 1");

                let filtered_wins: Vec<&WindowEntry> = if let Some(did) = active_desk_id {
                    let exact: Vec<&WindowEntry> =
                        tv_windows.iter().filter(|w| w.desktop_id == Some(did)).collect();
                    if exact.is_empty() && !tv_windows.is_empty() && d_count <= 1 {
                        tv_windows.iter().collect()
                    } else {
                        exact
                    }
                } else {
                    tv_windows.iter().collect()
                };

                // Header (44 DIP)
                let hdr_h = 30.0 * s;
                let win_lbl = if filtered_wins.len() == 1 {
                    "1 window".to_string()
                } else {
                    format!("{} windows", filtered_wins.len())
                };
                renderer.draw_text(
                    "Task View",
                    RectF::new(pad, pad, 96.0 * s, hdr_h),
                    15.0 * s,
                    FontKind::SemiBold,
                    Align::Left,
                    pal.text,
                    false,
                );
                renderer.draw_text(
                    &format!("{active_desk_name} · {win_lbl}"),
                    RectF::new(pad + 88.0 * s, pad + 2.0 * s, (w - pad * 2.0 - 170.0 * s).max(60.0), hdr_h - 2.0 * s),
                    11.5 * s,
                    FontKind::Regular,
                    Align::Left,
                    pal.muted,
                    true,
                );

                // Compact prev/next desktop arrow pills top-right
                let multi = d_count > 1;
                let can_prev = multi && vd_snapshot.current_idx > 0;
                let can_next = multi && vd_snapshot.current_idx + 1 < d_count;
                let arrow_w = 30.0 * s;
                let arrow_h = 26.0 * s;
                let next_r = RectF::new(w - pad - arrow_w, pad + 2.0 * s, arrow_w, arrow_h);
                let prev_r = RectF::new(next_r.x - arrow_w - 6.0 * s, pad + 2.0 * s, arrow_w, arrow_h);
                let prev_hov = can_prev && hover_idx == Some(zones.len());
                draw_glass_card(&renderer, prev_r, 8.0 * s, prev_hov, false, &pal);
                renderer.draw_text(
                    "\u{E76B}",
                    prev_r,
                    10.5 * s,
                    FontKind::Glyph,
                    Align::Center,
                    if can_prev { pal.text } else { pal.muted.with_alpha(pal.muted.a * 0.45) },
                    false,
                );
                if can_prev {
                    zones.push(HitZone {
                        rect: prev_r,
                        action: FlyoutAction::DesktopPrev,
                    });
                }
                let next_hov = can_next && hover_idx == Some(zones.len());
                draw_glass_card(&renderer, next_r, 8.0 * s, next_hov, false, &pal);
                renderer.draw_text(
                    "\u{E76C}",
                    next_r,
                    10.5 * s,
                    FontKind::Glyph,
                    Align::Center,
                    if can_next { pal.text } else { pal.muted.with_alpha(pal.muted.a * 0.45) },
                    false,
                );
                if can_next {
                    zones.push(HitZone {
                        rect: next_r,
                        action: FlyoutAction::DesktopNext,
                    });
                }

                // Bottom Virtual Desktops strip geometry (reserved 104 DIP + pad)
                let strip_total_h = 104.0 * s;
                let strip_y = (h - pad - strip_total_h).max(pad + hdr_h + 60.0 * s);

                // Middle: 3-column Open Windows grid
                let vp_y = pad + 42.0 * s;
                let vp_h = (strip_y - 10.0 * s - vp_y).max(40.0 * s);
                let vp = RectF::new(pad, vp_y, w - pad * 2.0, vp_h);
                scroll_viewport = vp;

                if filtered_wins.is_empty() {
                    renderer.draw_text(
                        &format!("No open windows on {active_desk_name}"),
                        RectF::new(vp.x, vp.y + (vp.h - 28.0 * s) * 0.5, vp.w, 28.0 * s),
                        12.5 * s,
                        FontKind::Regular,
                        Align::Center,
                        pal.muted,
                        false,
                    );
                } else {
                    let cols = 3usize;
                    let gap = 10.0 * s;
                    let card_h = 98.0 * s;
                    let rows = (filtered_wins.len() + cols - 1) / cols;
                    let content_h = rows as f32 * (card_h + gap) - gap;
                    scroll_content_h = content_h;
                    scroll_max = (content_h - vp.h).max(0.0);
                    let eff_scroll = anim_scroll_y.clamp(0.0, scroll_max);
                    let usable_w = if scroll_max > 0.0 {
                        vp.w - 8.0 * s
                    } else {
                        vp.w
                    };
                    let card_w = ((usable_w - gap * (cols as f32 - 1.0)) / cols as f32).floor();

                    renderer.push_clip(vp);
                    for (idx, win) in filtered_wins.iter().enumerate() {
                        let col = idx % cols;
                        let row = idx / cols;
                        let cx = vp.x + col as f32 * (card_w + gap);
                        let cy = vp.y - eff_scroll + row as f32 * (card_h + gap);
                        if cy + card_h < vp.y || cy > vp.y + vp.h {
                            continue;
                        }
                        let card_r = RectF::new(cx, cy, card_w, card_h);
                        let close_r = RectF::new(cx + card_w - 26.0 * s, cy + 6.0 * s, 20.0 * s, 20.0 * s);
                        let move_r = RectF::new(close_r.x - 22.0 * s, cy + 6.0 * s, 20.0 * s, 20.0 * s);

                        // Push zones first so hover indices match exact clipped pushes
                        let mut card_z_idx = None;
                        if let Some(clipped) = intersect_rect(card_r, vp) {
                            card_z_idx = Some(zones.len());
                            zones.push(HitZone {
                                rect: clipped,
                                action: FlyoutAction::FocusWindow(win.hwnd),
                            });
                        }
                        let mut move_z_idx = None;
                        if multi {
                            if let Some(clipped) = intersect_rect(move_r, vp) {
                                move_z_idx = Some(zones.len());
                                zones.push(HitZone {
                                    rect: clipped,
                                    action: FlyoutAction::MoveWindowNextDesktop {
                                        hwnd: win.hwnd,
                                        current_desktop_idx: vd_snapshot.current_idx,
                                    },
                                });
                            }
                        }
                        let mut close_z_idx = None;
                        if let Some(clipped) = intersect_rect(close_r, vp) {
                            close_z_idx = Some(zones.len());
                            zones.push(HitZone {
                                rect: clipped,
                                action: FlyoutAction::CloseWindow(win.hwnd),
                            });
                        }

                        let card_hov = hover_idx == card_z_idx && card_z_idx.is_some();
                        let move_hov = hover_idx == move_z_idx && move_z_idx.is_some();
                        let close_hov = hover_idx == close_z_idx && close_z_idx.is_some();

                        draw_glass_card(&renderer, card_r, 12.0 * s, card_hov, win.is_active, &pal);

                        // Top row: icon + friendly app name + move/close buttons
                        if let Some(store) = &icons {
                            if let Some((ckey, px)) = store.get_or_queue(
                                &win.app_key,
                                &win.exe_path,
                                win.aumid.as_deref(),
                                Some(win.hwnd),
                                24,
                            ) {
                                if let Some(bmp) = renderer.get_or_upload_icon(&ckey, &px) {
                                    renderer.draw_bitmap(
                                        &bmp,
                                        RectF::new(cx + 10.0 * s, cy + 8.0 * s, 18.0 * s, 18.0 * s),
                                        anim_open,
                                    );
                                }
                            }
                        }
                        let app_label = win
                            .display_name
                            .as_deref()
                            .filter(|n| !n.trim().is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(|| friendly_app_name(&win.exe_path, &win.app_key));
                        let right_btns_w = if multi { 54.0 * s } else { 32.0 * s };
                        renderer.draw_text(
                            &app_label,
                            RectF::new(
                                cx + 33.0 * s,
                                cy + 8.0 * s,
                                (card_w - 38.0 * s - right_btns_w).max(24.0),
                                18.0 * s,
                            ),
                            10.5 * s,
                            FontKind::Medium,
                            Align::Left,
                            pal.muted,
                            true,
                        );

                        if multi {
                            if move_hov {
                                renderer.fill_rounded_rect(move_r, 5.0 * s, pal.hover_tile);
                            }
                            renderer.draw_text(
                                "\u{E72A}",
                                move_r,
                                9.5 * s,
                                FontKind::Glyph,
                                Align::Center,
                                if move_hov { pal.accent } else { pal.muted },
                                false,
                            );
                        }
                        if close_hov {
                            renderer.fill_rounded_rect(close_r, 5.0 * s, pal.danger);
                        }
                        renderer.draw_text(
                            "×",
                            close_r,
                            13.0 * s,
                            FontKind::SemiBold,
                            Align::Center,
                            if close_hov { pal.accent_text } else { pal.muted },
                            false,
                        );

                        // Middle: 2-line wrapped window title
                        renderer.draw_text_multiline(
                            &win.title,
                            RectF::new(cx + 10.0 * s, cy + 32.0 * s, card_w - 20.0 * s, 38.0 * s),
                            12.0 * s,
                            FontKind::SemiBold,
                            pal.text,
                        );

                        // Bottom: status dot + state label
                        let dot_col = if win.is_active { pal.accent } else { pal.muted.with_alpha(pal.muted.a * 0.6) };
                        renderer.fill_circle(cx + 14.0 * s, cy + card_h - 14.0 * s, 3.0 * s, dot_col);
                        let state_lbl = if win.is_active {
                            "Active"
                        } else if win.is_minimized {
                            "Minimized"
                        } else {
                            "Open"
                        };
                        renderer.draw_text(
                            state_lbl,
                            RectF::new(cx + 22.0 * s, cy + card_h - 22.0 * s, card_w - 32.0 * s, 16.0 * s),
                            10.0 * s,
                            FontKind::Regular,
                            Align::Left,
                            pal.muted,
                            false,
                        );
                    }
                    draw_scrollbar(&renderer, vp, content_h, eff_scroll, &pal, s);
                    renderer.pop_clip();
                }

                // Bottom: Virtual Desktops Strip
                renderer.draw_line(
                    pad,
                    strip_y,
                    w - pad,
                    strip_y,
                    pal.flyout_border,
                    1.0,
                );
                let slbl_y = strip_y + 8.0 * s;
                renderer.draw_text(
                    "Desktops",
                    RectF::new(pad, slbl_y, 120.0 * s, 18.0 * s),
                    11.5 * s,
                    FontKind::SemiBold,
                    Align::Left,
                    pal.text,
                    false,
                );
                let d_summary = if d_count == 1 {
                    "1 desktop".to_string()
                } else {
                    format!("{d_count} desktops")
                };
                renderer.draw_text(
                    &d_summary,
                    RectF::new(w - pad - 120.0 * s, slbl_y, 120.0 * s, 18.0 * s),
                    10.5 * s,
                    FontKind::Regular,
                    Align::Right,
                    pal.muted,
                    false,
                );

                let tiles_y = slbl_y + 26.0 * s;
                let tile_h = 66.0 * s;
                let t_gap = 8.0 * s;
                let total_slots = (d_count + 1).max(2);
                let raw_tw = ((w - pad * 2.0 - t_gap * (total_slots - 1) as f32) / total_slots as f32).floor();
                let tile_w = raw_tw.clamp(88.0 * s, 144.0 * s);
                let mut tx = pad;

                for d in desktops {
                    if tx + tile_w > w - pad + 1.0 {
                        break;
                    }
                    let tr = RectF::new(tx, tiles_y, tile_w, tile_h);
                    let d_close_r = RectF::new(tr.x + tr.w - 22.0 * s, tr.y + 5.0 * s, 17.0 * s, 17.0 * s);

                    let t_z_idx = zones.len();
                    zones.push(HitZone {
                        rect: tr,
                        action: FlyoutAction::DesktopSwitch(d.index),
                    });
                    let dc_z_idx = if multi {
                        let idx = zones.len();
                        zones.push(HitZone {
                            rect: d_close_r,
                            action: FlyoutAction::DesktopClose(d.index),
                        });
                        Some(idx)
                    } else {
                        None
                    };
                    let t_hov = hover_idx == Some(t_z_idx);
                    let dc_hov = dc_z_idx.is_some() && hover_idx == dc_z_idx;

                    if d.is_current {
                        renderer.draw_liquid_glass_panel(
                            tr,
                            10.0 * s,
                            pal.selected_top,
                            pal.selected_bot,
                            pal.sheen_top,
                            pal.accent.with_alpha(0.75),
                            pal.accent.with_alpha(0.50),
                            pal.accent.with_alpha(0.35),
                        );
                        let ind_w = (tr.w * 0.42).max(24.0 * s);
                        renderer.fill_rounded_rect(
                            RectF::new(tr.x + (tr.w - ind_w) * 0.5, tr.y + tr.h - 4.0 * s, ind_w, 3.0 * s),
                            1.5 * s,
                            pal.accent,
                        );
                    } else {
                        draw_glass_card(&renderer, tr, 10.0 * s, t_hov, false, &pal);
                    }

                    renderer.draw_text(
                        &d.name,
                        RectF::new(
                            tr.x + 10.0 * s,
                            tr.y + 10.0 * s,
                            (tr.w - if multi { 34.0 * s } else { 20.0 * s }).max(24.0),
                            18.0 * s,
                        ),
                        12.0 * s,
                        FontKind::SemiBold,
                        Align::Left,
                        pal.text,
                        true,
                    );
                    let wc_txt = match d.window_count {
                        0 => "Empty".to_string(),
                        1 => "1 window".to_string(),
                        n => format!("{n} windows"),
                    };
                    renderer.draw_text(
                        &wc_txt,
                        RectF::new(tr.x + 10.0 * s, tr.y + 34.0 * s, tr.w - 20.0 * s, 16.0 * s),
                        10.5 * s,
                        FontKind::Regular,
                        Align::Left,
                        if d.is_current { pal.accent } else { pal.muted },
                        true,
                    );

                    if multi {
                        if dc_hov {
                            renderer.fill_rounded_rect(d_close_r, 4.0 * s, pal.danger);
                        }
                        renderer.draw_text(
                            "×",
                            d_close_r,
                            11.5 * s,
                            FontKind::SemiBold,
                            Align::Center,
                            if dc_hov { pal.accent_text } else { pal.muted },
                            false,
                        );
                    }
                    tx += tile_w + t_gap;
                }

                // Rightmost "+ New desktop" tile
                let avail_new = (w - pad - tx).min(tile_w);
                if avail_new >= 64.0 * s {
                    let nr = RectF::new(tx, tiles_y, avail_new, tile_h);
                    let n_hov = hover_idx == Some(zones.len());
                    draw_glass_card(&renderer, nr, 10.0 * s, n_hov, false, &pal);
                    renderer.draw_text(
                        "+",
                        RectF::new(nr.x, nr.y + 10.0 * s, nr.w, 22.0 * s),
                        18.0 * s,
                        FontKind::SemiBold,
                        Align::Center,
                        if n_hov { pal.accent } else { pal.text },
                        false,
                    );
                    renderer.draw_text(
                        "New desktop",
                        RectF::new(nr.x + 4.0 * s, nr.y + 36.0 * s, nr.w - 8.0 * s, 16.0 * s),
                        10.5 * s,
                        FontKind::Medium,
                        Align::Center,
                        pal.muted,
                        true,
                    );
                    zones.push(HitZone {
                        rect: nr,
                        action: FlyoutAction::DesktopNew,
                    });
                }
            }
            FlyoutKind::AltTab => {
                let (cols, _, _, hdr_pad, hdr_h, gap, card_w) =
                    alt_tab_layout_dims(alt_tab_windows.len(), s);
                let card_h = 156.0 * s;
                let selected_title = alt_tab_windows
                    .get(alt_tab_selected)
                    .map(|win| win.title.as_str())
                    .unwrap_or("Switch windows");
                renderer.draw_text(
                    selected_title,
                    RectF::new(hdr_pad, hdr_pad - 2.0 * s, (w - hdr_pad * 2.0 - 175.0 * s).max(80.0), 24.0 * s),
                    13.5 * s,
                    FontKind::SemiBold,
                    Align::Left,
                    pal.text,
                    true,
                );
                let hint = if alt_tab_via_touchpad {
                    "Lift fingers to switch"
                } else {
                    "Release Alt  •  Esc cancels"
                };
                renderer.draw_text(
                    hint,
                    RectF::new(w - hdr_pad - 170.0 * s, hdr_pad - 1.0 * s, 170.0 * s, 22.0 * s),
                    10.5 * s,
                    FontKind::Regular,
                    Align::Right,
                    pal.muted,
                    true,
                );

                let vp_y = hdr_pad + hdr_h;
                let vp_h = (h - hdr_pad - vp_y).max(60.0 * s);
                let vp = RectF::new(hdr_pad, vp_y, w - hdr_pad * 2.0, vp_h);
                scroll_viewport = vp;

                let total_rows = (alt_tab_windows.len() + cols - 1) / cols;
                let content_h = (total_rows as f32 * (card_h + gap) - gap).max(0.0);
                scroll_content_h = content_h;
                scroll_max = (content_h - vp.h).max(0.0);
                let sel_row = alt_tab_selected / cols;
                let sel_top = sel_row as f32 * (card_h + gap);
                let mut eff_scroll = anim_scroll_y.clamp(0.0, scroll_max);
                if sel_top < eff_scroll {
                    eff_scroll = sel_top;
                } else if sel_top + card_h > eff_scroll + vp.h {
                    eff_scroll = (sel_top + card_h - vp.h).clamp(0.0, scroll_max);
                }

                let mut active_thumbs = Vec::with_capacity(alt_tab_windows.len());
                renderer.push_clip(vp);
                for (idx, win) in alt_tab_windows.iter().enumerate() {
                    let col = idx % cols;
                    let row = idx / cols;
                    let cx = vp.x + col as f32 * (card_w + gap);
                    let cy = vp.y - eff_scroll + row as f32 * (card_h + gap);
                    if cy + card_h < vp.y || cy > vp.y + vp.h {
                        continue;
                    }
                    let card_r = RectF::new(cx, cy, card_w, card_h);
                    let close_r = RectF::new(cx + card_w - 26.0 * s, cy + 5.0 * s, 20.0 * s, 20.0 * s);
                    let is_sel = idx == alt_tab_selected;

                    let mut card_z_idx = None;
                    if let Some(clipped) = intersect_rect(card_r, vp) {
                        card_z_idx = Some(zones.len());
                        zones.push(HitZone {
                            rect: clipped,
                            action: FlyoutAction::FocusWindow(win.hwnd),
                        });
                    }
                    let mut close_z_idx = None;
                    if let Some(clipped) = intersect_rect(close_r, vp) {
                        close_z_idx = Some(zones.len());
                        zones.push(HitZone {
                            rect: clipped,
                            action: FlyoutAction::CloseWindow(win.hwnd),
                        });
                    }
                    let card_hov = hover_idx == card_z_idx && card_z_idx.is_some();
                    let close_hov = hover_idx == close_z_idx && close_z_idx.is_some();

                    draw_glass_card(&renderer, card_r, 12.0 * s, card_hov, is_sel, &pal);
                    if is_sel {
                        renderer.stroke_rounded_rect(card_r, 12.0 * s, pal.accent, 2.0 * s);
                    }

                    // Top row: icon + app name + close button
                    let mut drew_sm_icon = false;
                    if let Some(store) = &icons {
                        if let Some((ckey, px)) = store.get_or_queue(
                            &win.app_key,
                            &win.exe_path,
                            win.aumid.as_deref(),
                            Some(win.hwnd),
                            24,
                        ) {
                            if let Some(bmp) = renderer.get_or_upload_icon(&ckey, &px) {
                                renderer.draw_bitmap(
                                    &bmp,
                                    RectF::new(cx + 9.0 * s, cy + 6.0 * s, 16.0 * s, 16.0 * s),
                                    1.0,
                                );
                                drew_sm_icon = true;
                            }
                        }
                    }
                    let app_label = win
                        .display_name
                        .as_deref()
                        .filter(|n| !n.trim().is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| friendly_app_name(&win.exe_path, &win.app_key));
                    if !drew_sm_icon {
                        let ch = app_label
                            .chars()
                            .find(|c| c.is_alphanumeric())
                            .map(|c| c.to_ascii_uppercase().to_string())
                            .unwrap_or_else(|| "•".to_string());
                        let badge = RectF::new(cx + 9.0 * s, cy + 6.0 * s, 16.0 * s, 16.0 * s);
                        renderer.fill_rounded_rect(badge, 4.0 * s, pal.hover_tile);
                        renderer.draw_text(&ch, badge, 9.5 * s, FontKind::SemiBold, Align::Center, pal.text, false);
                    }
                    renderer.draw_text(
                        &app_label,
                        RectF::new(cx + 30.0 * s, cy + 5.0 * s, card_w - 60.0 * s, 18.0 * s),
                        11.0 * s,
                        FontKind::Medium,
                        Align::Left,
                        if is_sel { pal.text } else { pal.muted },
                        true,
                    );
                    if close_hov {
                        renderer.fill_rounded_rect(close_r, 5.0 * s, pal.danger);
                    }
                    if card_hov || close_hov || is_sel {
                        renderer.draw_text(
                            "×",
                            close_r,
                            12.5 * s,
                            FontKind::SemiBold,
                            Align::Center,
                            if close_hov { pal.accent_text } else { pal.muted },
                            false,
                        );
                    }

                    // Preview slot: live DWM thumbnail for visible windows, icon fallback for minimized
                    let prev_r = RectF::new(
                        cx + 8.0 * s,
                        cy + 27.0 * s,
                        card_w - 16.0 * s,
                        card_h - 54.0 * s,
                    );
                    let inset_col = if pal.mode == ThemeMode::Dark {
                        Rgba::rgb_u8(0, 0, 0, 0.22)
                    } else {
                        Rgba::rgb_u8(255, 255, 255, 0.35)
                    };
                    renderer.fill_rounded_rect(prev_r, 8.0 * s, inset_col);

                    let thumb_ok = if !win.is_minimized && prev_r.y >= vp.y - 1.0 && prev_r.y + prev_r.h <= vp.y + vp.h + 1.0 {
                        let ok = update_alt_tab_thumbnail(hwnd, win.hwnd, prev_r);
                        if ok {
                            active_thumbs.push(win.hwnd);
                        }
                        ok
                    } else {
                        false
                    };
                    if !thumb_ok {
                        let big_sz = 38.0 * s;
                        let big_r = RectF::new(
                            prev_r.x + (prev_r.w - big_sz) * 0.5,
                            prev_r.y + (prev_r.h - big_sz) * 0.5 - if win.is_minimized { 8.0 * s } else { 0.0 },
                            big_sz,
                            big_sz,
                        );
                        if let Some(store) = &icons {
                            if let Some((ckey, px)) = store.get_or_queue(
                                &win.app_key,
                                &win.exe_path,
                                win.aumid.as_deref(),
                                Some(win.hwnd),
                                48,
                            ) {
                                if let Some(bmp) = renderer.get_or_upload_icon(&ckey, &px) {
                                    renderer.draw_bitmap(&bmp, big_r, 1.0);
                                }
                            }
                        }
                        if win.is_minimized {
                            renderer.draw_text(
                                "Minimized",
                                RectF::new(prev_r.x, big_r.y + big_sz + 2.0 * s, prev_r.w, 16.0 * s),
                                10.0 * s,
                                FontKind::Regular,
                                Align::Center,
                                pal.muted,
                                false,
                            );
                        }
                    }

                    // Bottom title label
                    renderer.draw_text(
                        &win.title,
                        RectF::new(cx + 9.0 * s, cy + card_h - 23.0 * s, card_w - 18.0 * s, 18.0 * s),
                        10.5 * s,
                        FontKind::Regular,
                        Align::Left,
                        pal.muted,
                        true,
                    );
                }
                renderer.pop_clip();
                retain_alt_tab_thumbnails(&active_thumbs);
            }
            FlyoutKind::WindowGroup { item_key } => {
                let item = items.iter().find(|i| &i.key == item_key);
                let title = item.map(|i| i.name.as_str()).unwrap_or("Windows");
                renderer.draw_text(
                    title,
                    RectF::new(pad, pad - 2.0, w - pad * 2.0 - 70.0 * s, 24.0 * s),
                    13.5 * s,
                    FontKind::SemiBold,
                    Align::Left,
                    pal.text,
                    true,
                );

                let new_r = RectF::new(w - pad - 64.0 * s, pad - 2.0, 64.0 * s, 24.0 * s);
                let new_hov = hover_idx == Some(zones.len());
                draw_glass_card(&renderer, new_r, 8.0 * s, new_hov, false, &pal);
                renderer.draw_text(
                    "+ New",
                    new_r,
                    11.5 * s,
                    FontKind::Medium,
                    Align::Center,
                    pal.text,
                    false,
                );
                zones.push(HitZone {
                    rect: new_r,
                    action: FlyoutAction::LaunchGroupNew(item_key.clone()),
                });

                let mut ry = pad + 30.0 * s;
                if let Some(it) = item {
                    for win in it.windows.iter().take(6) {
                        let row_r = RectF::new(pad, ry, w - pad * 2.0, 38.0 * s);
                        let hov = hover_idx == Some(zones.len());
                        draw_glass_card(&renderer, row_r, 9.0 * s, hov, win.is_active, &pal);
                        if win.is_active {
                            renderer.fill_rounded_rect(
                                RectF::new(pad + 2.0 * s, ry + 9.0 * s, 3.0 * s, 20.0 * s),
                                1.5 * s,
                                pal.accent,
                            );
                        }
                        renderer.draw_text(
                            &win.title,
                            RectF::new(pad + 12.0 * s, ry, row_r.w - 42.0 * s, 38.0 * s),
                            12.0 * s,
                            FontKind::Regular,
                            Align::Left,
                            pal.text,
                            true,
                        );
                        let cls_r = RectF::new(
                            row_r.x + row_r.w - 28.0 * s,
                            ry + 8.0 * s,
                            22.0 * s,
                            22.0 * s,
                        );
                        let cls_hov = hover_idx == Some(zones.len() + 1);
                        if cls_hov {
                            renderer.fill_rounded_rect(cls_r, 6.0 * s, pal.danger);
                        }
                        renderer.draw_text(
                            "×",
                            cls_r,
                            13.0 * s,
                            FontKind::SemiBold,
                            Align::Center,
                            pal.muted,
                            false,
                        );
                        zones.push(HitZone {
                            rect: row_r,
                            action: FlyoutAction::FocusWindow(win.hwnd),
                        });
                        zones.push(HitZone {
                            rect: cls_r,
                            action: FlyoutAction::CloseWindow(win.hwnd),
                        });
                        ry += 44.0 * s;
                    }
                }
            }
            FlyoutKind::KeyboardLayouts => {
                renderer.draw_text(
                    "Keyboard Layout",
                    RectF::new(pad, pad - 2.0, w - pad * 2.0, 22.0 * s),
                    13.5 * s,
                    FontKind::SemiBold,
                    Align::Left,
                    pal.text,
                    true,
                );
                let mut ry = pad + 28.0 * s;
                for lay in layouts.iter().take(6) {
                    let r = RectF::new(pad, ry, w - pad * 2.0, 38.0 * s);
                    let is_cur = lay.hkl == snapshot.keyboard.hkl;
                    let hov = hover_idx == Some(zones.len());
                    draw_glass_card(&renderer, r, 9.0 * s, hov, is_cur, &pal);
                    if is_cur {
                        renderer.fill_rounded_rect(
                            RectF::new(pad + 3.0 * s, ry + 9.0 * s, 3.0 * s, 20.0 * s),
                            1.5 * s,
                            pal.accent,
                        );
                    }
                    renderer.draw_text(
                        &lay.lang_short,
                        RectF::new(pad + 12.0 * s, ry, 40.0 * s, 38.0 * s),
                        12.0 * s,
                        FontKind::SemiBold,
                        Align::Left,
                        pal.accent,
                        false,
                    );
                    renderer.draw_text(
                        &lay.display_name,
                        RectF::new(pad + 54.0 * s, ry, r.w - 64.0 * s, 38.0 * s),
                        12.0 * s,
                        FontKind::Regular,
                        Align::Left,
                        pal.text,
                        true,
                    );
                    zones.push(HitZone {
                        rect: r,
                        action: FlyoutAction::SelectKeyboard(lay.hkl),
                    });
                    ry += 44.0 * s;
                }
            }
            FlyoutKind::Media => {
                let (eff_media, is_radio) =
                    effective_media_status(&snapshot.media, &snapshot.radio);
                let radio = &snapshot.radio;
                let inner_w = (w - pad * 2.0).max(120.0);

                // --- Top Now Playing card ---
                let now_h = (142.0 * s).round();
                let now_rc = RectF::new(pad, pad, inner_w, now_h);
                renderer.draw_liquid_glass_panel(
                    now_rc,
                    10.0 * s,
                    pal.card_top,
                    pal.card_bot,
                    pal.sheen_top,
                    pal.rim_top,
                    pal.rim_mid,
                    pal.rim_bot,
                );

                let c_pad = (12.0 * s).round();
                let src_label = if eff_media.active {
                    if !eff_media.source_app.trim().is_empty() {
                        eff_media.source_app.as_str()
                    } else {
                        "Media"
                    }
                } else {
                    "Media & Radio"
                };
                let badge_w = ((src_label.len() as f32 * 6.5 + 18.0) * s).clamp(58.0 * s, 140.0 * s);
                let badge_rc = RectF::new(now_rc.x + c_pad, now_rc.y + (10.0 * s).round(), badge_w, 20.0 * s);
                let badge_bg = if eff_media.active && eff_media.is_playing {
                    pal.accent.with_alpha(0.18)
                } else {
                    pal.hover_tile
                };
                renderer.fill_rounded_rect(badge_rc, 10.0 * s, badge_bg);
                renderer.draw_text(
                    src_label,
                    badge_rc,
                    10.0 * s,
                    FontKind::SemiBold,
                    Align::Center,
                    if eff_media.active && eff_media.is_playing {
                        pal.accent
                    } else {
                        pal.muted
                    },
                    true,
                );

                if !is_radio && eff_media.active {
                    let open_w = (58.0 * s).round();
                    let open_rc = RectF::new(
                        now_rc.x + now_rc.w - c_pad - open_w,
                        now_rc.y + (10.0 * s).round(),
                        open_w,
                        20.0 * s,
                    );
                    let open_hov = hover_idx == Some(zones.len());
                    renderer.fill_rounded_rect(
                        open_rc,
                        10.0 * s,
                        if open_hov { pal.hover_tile } else { pal.hover_tile.with_alpha(0.55) },
                    );
                    renderer.draw_text(
                        "Open \u{2197}",
                        open_rc,
                        10.0 * s,
                        FontKind::Medium,
                        Align::Center,
                        pal.text,
                        false,
                    );
                    zones.push(HitZone {
                        rect: open_rc,
                        action: FlyoutAction::MediaFocusApp,
                    });
                }

                // Icon badge + Title / Artist
                let art_sz = (42.0 * s).round();
                let art_rc = RectF::new(now_rc.x + c_pad, now_rc.y + (38.0 * s).round(), art_sz, art_sz);
                let art_bg = if eff_media.active && eff_media.is_playing {
                    pal.accent.with_alpha(0.20)
                } else {
                    pal.hover_tile
                };
                renderer.fill_rounded_rect(art_rc, 10.0 * s, art_bg);
                renderer.stroke_rounded_rect(
                    art_rc.inset(0.5, 0.5),
                    9.5 * s,
                    if eff_media.active && eff_media.is_playing {
                        pal.accent.with_alpha(0.55)
                    } else {
                        pal.rim_mid
                    },
                    1.0,
                );
                renderer.draw_text(
                    "\u{E8D6}",
                    art_rc,
                    18.0 * s,
                    FontKind::Glyph,
                    Align::Center,
                    if eff_media.active && eff_media.is_playing {
                        pal.accent
                    } else {
                        pal.muted
                    },
                    false,
                );

                let tx = art_rc.x + art_rc.w + (10.0 * s).round();
                let tw = (now_rc.x + now_rc.w - c_pad - tx).max(40.0);
                let title_str = if eff_media.active && !eff_media.title.trim().is_empty() {
                    eff_media.title.as_str()
                } else {
                    "Nothing playing"
                };
                let sub_str = if eff_media.active {
                    if !eff_media.artist.trim().is_empty() {
                        eff_media.artist.as_str()
                    } else if eff_media.is_playing {
                        "Playing"
                    } else {
                        "Paused"
                    }
                } else {
                    "Pick a Lofi Radio station below"
                };
                renderer.draw_text(
                    title_str,
                    RectF::new(tx, art_rc.y + (2.0 * s).round(), tw, 20.0 * s),
                    13.5 * s,
                    FontKind::SemiBold,
                    Align::Left,
                    pal.text,
                    true,
                );
                renderer.draw_text(
                    sub_str,
                    RectF::new(tx, art_rc.y + (22.0 * s).round(), tw, 18.0 * s),
                    11.0 * s,
                    FontKind::Regular,
                    Align::Left,
                    pal.muted,
                    true,
                );

                // Transport buttons centered along bottom of top card
                let btn_y = now_rc.y + now_rc.h - (48.0 * s).round();
                let side_sz = (34.0 * s).round();
                let play_w = (46.0 * s).round();
                let t_gap = (12.0 * s).round();
                let total_tw = side_sz * 2.0 + play_w + t_gap * 2.0;
                let tx0 = (now_rc.x + (now_rc.w - total_tw) * 0.5).round();

                let prev_rc = RectF::new(tx0, btn_y + (2.0 * s).round(), side_sz, side_sz);
                let prev_hov = hover_idx == Some(zones.len());
                renderer.fill_rounded_rect(
                    prev_rc,
                    side_sz * 0.5,
                    if prev_hov { pal.hover_tile } else { pal.hover_tile.with_alpha(0.45) },
                );
                renderer.draw_text(
                    "\u{E892}",
                    prev_rc,
                    13.0 * s,
                    FontKind::Glyph,
                    Align::Center,
                    pal.text,
                    false,
                );
                zones.push(HitZone {
                    rect: prev_rc,
                    action: FlyoutAction::MediaPrev,
                });

                let play_h = (38.0 * s).round();
                let play_rc = RectF::new(prev_rc.x + side_sz + t_gap, btn_y, play_w, play_h);
                let play_hov = hover_idx == Some(zones.len());
                let play_bg = if play_hov {
                    pal.accent
                } else {
                    pal.accent.with_alpha(0.90)
                };
                renderer.fill_rounded_rect(play_rc, play_h * 0.5, play_bg);
                renderer.draw_text(
                    if eff_media.active && eff_media.is_playing {
                        "\u{E769}"
                    } else {
                        "\u{E768}"
                    },
                    play_rc,
                    14.5 * s,
                    FontKind::Glyph,
                    Align::Center,
                    pal.accent_text,
                    false,
                );
                zones.push(HitZone {
                    rect: play_rc,
                    action: FlyoutAction::MediaPlayPause,
                });

                let next_rc = RectF::new(play_rc.x + play_w + t_gap, btn_y + (2.0 * s).round(), side_sz, side_sz);
                let next_hov = hover_idx == Some(zones.len());
                renderer.fill_rounded_rect(
                    next_rc,
                    side_sz * 0.5,
                    if next_hov { pal.hover_tile } else { pal.hover_tile.with_alpha(0.45) },
                );
                renderer.draw_text(
                    "\u{E893}",
                    next_rc,
                    13.0 * s,
                    FontKind::Glyph,
                    Align::Center,
                    pal.text,
                    false,
                );
                zones.push(HitZone {
                    rect: next_rc,
                    action: FlyoutAction::MediaNext,
                });

                // --- Bottom Radio section ---
                let mut ry = now_rc.y + now_rc.h + (12.0 * s).round();
                let radio_hdr = format!("Radio  \u{00B7}  {}", LOFI_STATIONS.len());
                renderer.draw_text(
                    &radio_hdr,
                    RectF::new(pad, ry, 140.0 * s, 20.0 * s),
                    12.5 * s,
                    FontKind::SemiBold,
                    Align::Left,
                    pal.text,
                    false,
                );

                if radio.active_station.is_some() {
                    let stop_w = (46.0 * s).round();
                    let stop_rc = RectF::new(w - pad - stop_w, ry, stop_w, 20.0 * s);
                    let stop_hov = hover_idx == Some(zones.len());
                    renderer.fill_rounded_rect(
                        stop_rc,
                        10.0 * s,
                        if stop_hov {
                            pal.danger.with_alpha(0.28)
                        } else {
                            pal.hover_tile
                        },
                    );
                    renderer.draw_text(
                        "Stop",
                        stop_rc,
                        10.0 * s,
                        FontKind::SemiBold,
                        Align::Center,
                        if stop_hov { pal.danger } else { pal.muted },
                        false,
                    );
                    zones.push(HitZone {
                        rect: stop_rc,
                        action: FlyoutAction::RadioStop,
                    });

                    let st_txt = if radio.is_reconnecting {
                        "Reconnecting..."
                    } else if radio.is_buffering {
                        "Connecting..."
                    } else if radio.is_playing {
                        "\u{25CF} Live"
                    } else if !radio.error.is_empty() {
                        "Stream error"
                    } else {
                        "Paused"
                    };
                    renderer.draw_text(
                        st_txt,
                        RectF::new(stop_rc.x - 106.0 * s, ry, 98.0 * s, 20.0 * s),
                        10.0 * s,
                        FontKind::Medium,
                        Align::Right,
                        if !radio.error.is_empty()
                            && !radio.is_playing
                            && !radio.is_buffering
                            && !radio.is_reconnecting
                        {
                            pal.danger
                        } else if radio.is_playing {
                            pal.accent
                        } else {
                            pal.muted
                        },
                        false,
                    );
                } else if !radio.error.is_empty() {
                    renderer.draw_text(
                        "Stream error",
                        RectF::new(w - pad - 100.0 * s, ry, 100.0 * s, 20.0 * s),
                        10.0 * s,
                        FontKind::Medium,
                        Align::Right,
                        pal.danger,
                        false,
                    );
                }
                ry += (26.0 * s).round();

                let vol_h = (30.0 * s).round();
                let vol_y = h - pad - vol_h;
                let row_h = (38.0 * s).round();
                let row_gap = (6.0 * s).round();
                let vp_h = (vol_y - (8.0 * s).round() - ry).max(60.0 * s);
                let vp = RectF::new(pad, ry, inner_w, vp_h);
                scroll_viewport = vp;
                let content_h = if LOFI_STATIONS.is_empty() {
                    0.0
                } else {
                    LOFI_STATIONS.len() as f32 * (row_h + row_gap) - row_gap
                };
                scroll_content_h = content_h;
                scroll_max = (content_h - vp.h).max(0.0);
                let eff_scroll = anim_scroll_y.clamp(0.0, scroll_max);
                let row_w = if scroll_max > 0.0 {
                    vp.w - (8.0 * s).round()
                } else {
                    vp.w
                };

                renderer.push_clip(vp);
                for (idx, st) in LOFI_STATIONS.iter().enumerate() {
                    let row_y = vp.y - eff_scroll + idx as f32 * (row_h + row_gap);
                    if row_y + row_h < vp.y || row_y > vp.y + vp.h {
                        continue;
                    }
                    let row_rc = RectF::new(vp.x, row_y, row_w, row_h);
                    let is_active = radio.active_station == Some(idx);
                    let is_live = is_active && (radio.is_playing || radio.is_buffering);
                    let hov = hover_idx == Some(zones.len());

                    let bg = if is_active {
                        pal.selected_top
                    } else if hov {
                        pal.hover_tile
                    } else {
                        pal.card_top
                    };
                    renderer.fill_rounded_rect(row_rc, 8.0 * s, bg);
                    renderer.stroke_rounded_rect(
                        row_rc.inset(0.5, 0.5),
                        7.5 * s,
                        if is_active {
                            pal.accent.with_alpha(0.70)
                        } else {
                            pal.rim_mid
                        },
                        1.0,
                    );

                    let ic_rc = RectF::new(row_rc.x + (8.0 * s).round(), row_rc.y, 24.0 * s, row_rc.h);
                    renderer.draw_text(
                        if is_live { "\u{E769}" } else { "\u{E768}" },
                        ic_rc,
                        11.5 * s,
                        FontKind::Glyph,
                        Align::Center,
                        if is_active { pal.accent } else { pal.text },
                        false,
                    );

                    let label_x = ic_rc.x + ic_rc.w + (6.0 * s).round();
                    let right_pad = if is_active { 56.0 * s } else { 10.0 * s };
                    let label_w = (row_rc.x + row_rc.w - right_pad - label_x).max(40.0);
                    renderer.draw_text(
                        st.name,
                        RectF::new(label_x, row_rc.y + (3.0 * s).round(), label_w, 17.0 * s),
                        12.0 * s,
                        FontKind::SemiBold,
                        Align::Left,
                        pal.text,
                        true,
                    );
                    renderer.draw_text(
                        st.subtitle,
                        RectF::new(label_x, row_rc.y + (19.0 * s).round(), label_w, 15.0 * s),
                        10.0 * s,
                        FontKind::Regular,
                        Align::Left,
                        pal.muted,
                        true,
                    );

                    if is_active {
                        let tag_lbl = if radio.is_reconnecting {
                            "RETRY"
                        } else if radio.is_buffering {
                            "WAIT"
                        } else if radio.is_playing {
                            "LIVE"
                        } else {
                            "PAUSED"
                        };
                        renderer.draw_text(
                            tag_lbl,
                            RectF::new(row_rc.x + row_rc.w - 54.0 * s, row_rc.y, 44.0 * s, row_rc.h),
                            9.5 * s,
                            FontKind::SemiBold,
                            Align::Right,
                            if is_live { pal.accent } else { pal.muted },
                            false,
                        );
                    }

                    push_clipped_zone(
                        &mut zones,
                        vp,
                        row_rc,
                        FlyoutAction::RadioSelectStation(idx),
                    );
                }
                draw_scrollbar(&renderer, vp, content_h, eff_scroll, &pal, s);
                renderer.pop_clip();

                // Bottom Radio Volume Slider
                let spk_rc = RectF::new(pad, vol_y, 24.0 * s, vol_h);
                let spk_glyph = if radio.volume_pct == 0 {
                    "\u{E74F}"
                } else if radio.volume_pct < 35 {
                    "\u{E993}"
                } else if radio.volume_pct < 70 {
                    "\u{E994}"
                } else {
                    "\u{E767}"
                };
                renderer.draw_text(
                    spk_glyph,
                    spk_rc,
                    13.0 * s,
                    FontKind::Glyph,
                    Align::Center,
                    pal.muted,
                    false,
                );
                let pct_w = (36.0 * s).round();
                let sl_x = spk_rc.x + spk_rc.w + (6.0 * s).round();
                let sl_w = (w - pad - pct_w - sl_x - (4.0 * s).round()).max(60.0);
                let sl_rc = RectF::new(sl_x, vol_y, sl_w, vol_h);
                radio_slider_rect = sl_rc;
                let ks = if hover_idx == Some(zones.len())
                    || dragging_slider == DragSlider::RadioVolume
                {
                    anim_knob_scale
                } else {
                    1.0
                };
                draw_slider(
                    &renderer,
                    sl_rc,
                    radio.volume_pct as f32 / 100.0,
                    ks,
                    &pal,
                    s,
                );
                zones.push(HitZone {
                    rect: sl_rc,
                    action: FlyoutAction::RadioVolumeSlider,
                });
                renderer.draw_text(
                    &format!("{}%", radio.volume_pct),
                    RectF::new(w - pad - pct_w, vol_y, pct_w, vol_h),
                    11.0 * s,
                    FontKind::Medium,
                    Align::Right,
                    pal.muted,
                    false,
                );
            }
            FlyoutKind::TrayOverflow => {
                let pad_t = (8.0 * s).round();
                let cell_sz = (34.0 * s).round();
                let gap = (4.0 * s).round();
                let tip_h = (18.0 * s).round();
                let cols = 4usize;
                let eff_cols = tray_apps.len().clamp(1, cols);
                let total_grid_w =
                    eff_cols as f32 * cell_sz + eff_cols.saturating_sub(1) as f32 * gap;
                let grid_x0 = ((w - total_grid_w) * 0.5).round().max(pad_t);
                let grid_y = pad_t;
                let mut hovered_label: Option<String> = None;

                if !tray_apps.is_empty() {
                    for (idx, app) in tray_apps.iter().take(16).enumerate() {
                        let col = idx % cols;
                        let row = idx / cols;
                        let cx = grid_x0 + col as f32 * (cell_sz + gap);
                        let cy = grid_y + row as f32 * (cell_sz + gap);
                        let r = RectF::new(cx, cy, cell_sz, cell_sz);
                        let hov = hover_idx == Some(zones.len());
                        if hov {
                            let tip = app.tooltip.trim();
                            hovered_label = Some(if !tip.is_empty() {
                                tip.to_string()
                            } else {
                                app.name.clone()
                            });
                            renderer.fill_rounded_rect(r, 7.0 * s, pal.flyout_card_hover);
                        }

                        let isz = (18.0 * s).round();
                        let icon_r = RectF::new(
                            (cx + (cell_sz - isz) * 0.5).round(),
                            (cy + (cell_sz - isz) * 0.5).round(),
                            isz,
                            isz,
                        );
                        let live_px = tray.as_ref().and_then(|t| t.get_live_icon_pixels(app));
                        let drawn_live = if let Some((ckey, px)) = live_px {
                            if let Some(bmp) = renderer.get_or_upload_icon(&ckey, &px) {
                                renderer.draw_bitmap(&bmp, icon_r, anim_open);
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if !drawn_live {
                            if let Some(store) = &icons {
                                if let Some((ckey, px)) =
                                    store.get_or_queue(&app.key, &app.exe_path, None, None, 24)
                                {
                                    if let Some(bmp) = renderer.get_or_upload_icon(&ckey, &px) {
                                        renderer.draw_bitmap(&bmp, icon_r, anim_open);
                                    }
                                }
                            }
                        }
                        tray_icon_rects.push((r, app.clone()));
                        zones.push(HitZone {
                            rect: r,
                            action: FlyoutAction::ActivateTrayApp(app.clone()),
                        });
                    }
                }

                // Slim hover tooltip line — blank when nothing is hovered for a clean minimal look.
                let foot_txt = if tray_apps.is_empty() {
                    Some("No hidden icons")
                } else {
                    hovered_label.as_deref()
                };
                if let Some(txt) = foot_txt {
                    let foot_y = h - tip_h - (2.0 * s).round();
                    renderer.draw_text(
                        txt,
                        RectF::new(pad_t, foot_y, (w - pad_t * 2.0).max(1.0), tip_h),
                        10.0 * s,
                        FontKind::Regular,
                        Align::Center,
                        pal.muted,
                        true,
                    );
                }
            }
        }

        if let Ok(recreated) = renderer.end_draw() {
            target_recreated = recreated;
        }
    }

    let (need_recreate_repaint, report_rects, tray_for_rects) = {
        let mut g = flyout_lock().lock();
        g.renderer = Some(renderer);
        g.zones = zones;
        g.vol_slider_rect = vol_slider_rect;
        g.bright_slider_rect = bright_slider_rect;
        g.radio_slider_rect = radio_slider_rect;
        g.app_slider_rects = app_slider_rects;
        let report_rects = if matches!(g.kind, FlyoutKind::TrayOverflow) && !tray_icon_rects.is_empty() {
            let tx = g.target_x;
            let ty = g.target_y;
            tray_icon_rects
                .iter()
                .map(|(r, app)| {
                    (
                        app.clone(),
                        RECT {
                            left: tx + r.x.round() as i32,
                            top: ty + r.y.round() as i32,
                            right: tx + (r.x + r.w).round() as i32,
                            bottom: ty + (r.y + r.h).round() as i32,
                        },
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        g.tray_icon_rects = tray_icon_rects;
        g.cal_cell_rects = cal_cell_rects;
        g.cal_grid_rect = cal_grid_rect;
        g.scroll_viewport = scroll_viewport;
        g.scroll_content_h = scroll_content_h;
        g.scroll_max = scroll_max;
        let retry = if target_recreated {
            if !prev_retry {
                g.recreate_retry_pending = true;
                true
            } else {
                false
            }
        } else {
            g.recreate_retry_pending = false;
            false
        };
        (retry, report_rects, g.tray.clone())
    };
    if !report_rects.is_empty() {
        if let Some(t) = tray_for_rects {
            for (app, rc) in report_rects {
                t.report_icon_rect(&app, rc);
            }
        }
    }
    if need_recreate_repaint {
        invalidate_flyout(hwnd);
    }
}

fn draw_subpage_header(
    renderer: &D2dRenderer,
    title: &str,
    left_x: f32,
    w: f32,
    s: f32,
    pal: &TaskbarPalette,
    hover_idx: Option<usize>,
    zones: &mut Vec<HitZone>,
) {
    let top_y = (14.0 * s).round() - 4.0;
    let back_r = RectF::new(left_x, top_y, 28.0 * s, 26.0 * s);
    let hov = hover_idx == Some(zones.len());
    draw_glass_card(renderer, back_r, 7.0 * s, hov, false, pal);
    renderer.draw_text(
        "\u{E72B}",
        back_r,
        12.5 * s,
        FontKind::Glyph,
        Align::Center,
        pal.text,
        false,
    );
    zones.push(HitZone {
        rect: back_r,
        action: FlyoutAction::QsBackMain,
    });
    renderer.draw_text(
        title,
        RectF::new(left_x + 34.0 * s, top_y + 2.0, w - 120.0 * s, 22.0 * s),
        14.0 * s,
        FontKind::SemiBold,
        Align::Left,
        pal.text,
        true,
    );
}

fn draw_glass_card(
    renderer: &D2dRenderer,
    rect: RectF,
    radius: f32,
    hovered: bool,
    active: bool,
    pal: &TaskbarPalette,
) {
    let (top, bot, rim_t) = if active {
        (pal.selected_top, pal.selected_bot, pal.accent.with_alpha(pal.accent.a * 0.72))
    } else if hovered {
        (
            pal.flyout_card_hover,
            pal.flyout_card_hover.with_alpha(pal.flyout_card_hover.a * 0.72),
            pal.rim_top,
        )
    } else {
        (pal.card_top, pal.card_bot, pal.rim_top)
    };
    renderer.draw_liquid_glass_panel(
        rect,
        radius,
        top,
        bot,
        pal.sheen_top.with_alpha(pal.sheen_top.a * if active || hovered { 0.85 } else { 0.50 }),
        rim_t,
        pal.rim_mid,
        pal.rim_bot,
    );
}

/// Draws a crisp proportional Direct2D battery icon (outline + terminal cap + charge fill +
/// charging bolt when plugged in) so battery status stays legible across DPI scales and themes.
pub fn draw_vector_battery(
    renderer: &D2dRenderer,
    rect: RectF,
    bat: &BatteryStatus,
    pal: &TaskbarPalette,
    s: f32,
) {
    if !bat.present {
        renderer.draw_text(
            "\u{EA16}",
            rect,
            13.5 * s,
            FontKind::Glyph,
            Align::Center,
            pal.text,
            false,
        );
        return;
    }

    let body_w = (18.5 * s).round();
    let body_h = (10.5 * s).round();
    let cap_w = (2.0 * s).round().max(1.5);
    let cap_h = (4.5 * s).round().max(3.0);
    let total_w = body_w + cap_w + 1.0 * s;

    let bx = rect.x + (rect.w - total_w) * 0.5;
    let by = rect.y + (rect.h - body_h) * 0.5;
    let body_r = RectF::new(bx, by, body_w, body_h);
    let rad = (2.2 * s).max(1.5);

    renderer.stroke_rounded_rect(body_r, rad, pal.text.with_alpha(pal.text.a * 0.92), (1.3 * s).max(1.0));
    renderer.fill_rounded_rect(
        RectF::new(
            bx + body_w + 0.8 * s,
            by + (body_h - cap_h) * 0.5,
            cap_w,
            cap_h,
        ),
        1.0 * s,
        pal.text.with_alpha(pal.text.a * 0.85),
    );

    let inset = (2.2 * s).max(1.8);
    let max_fill_w = (body_w - inset * 2.0).max(2.0);
    let pct_frac = (bat.percent.min(100) as f32) / 100.0;
    let fill_w = (max_fill_w * pct_frac).max(if bat.percent > 0 { 2.0 * s } else { 0.0 });
    let plugged_or_charging = bat.charging || bat.on_ac;
    let fill_col = if bat.charging {
        pal.accent
    } else if bat.percent <= 20 && !bat.on_ac {
        pal.pill_flash
    } else {
        pal.text
    };
    if fill_w > 0.0 {
        renderer.fill_rounded_rect(
            RectF::new(bx + inset, by + inset, fill_w, (body_h - inset * 2.0).max(2.0)),
            1.0 * s,
            fill_col,
        );
    }

    if plugged_or_charging {
        let bolt_x = bx - 3.5 * s;
        let bolt_y = by - 4.5 * s;
        let bolt_sz = 11.0 * s;
        let badge_col = if pal.mode == ThemeMode::Dark {
            Rgba::rgb_u8(16, 20, 28, 0.92)
        } else {
            Rgba::rgb_u8(245, 248, 252, 0.92)
        };
        renderer.fill_circle(
            bolt_x + bolt_sz * 0.5,
            bolt_y + bolt_sz * 0.5,
            5.2 * s,
            badge_col,
        );
        renderer.draw_text(
            "\u{E945}",
            RectF::new(bolt_x, bolt_y, bolt_sz, bolt_sz),
            9.5 * s,
            FontKind::Glyph,
            Align::Center,
            pal.accent,
            false,
        );
    }
}

fn draw_slider(
    renderer: &D2dRenderer,
    rect: RectF,
    frac: f32,
    knob_scale: f32,
    pal: &TaskbarPalette,
    s: f32,
) {
    let f = frac.clamp(0.0, 1.0);
    let ks = knob_scale.clamp(0.85, 1.4);
    let track_h = (4.0 * s).round();
    let cy = rect.y + rect.h * 0.5;
    renderer.fill_rounded_rect(
        RectF::new(rect.x, cy - track_h * 0.5, rect.w, track_h),
        track_h * 0.5,
        pal.slider_track,
    );
    let fill_w = (rect.w * f).max(0.0);
    if fill_w > 0.0 {
        renderer.fill_rounded_gradient_v(
            RectF::new(rect.x, cy - track_h * 0.5, fill_w, track_h),
            track_h * 0.5,
            pal.accent,
            pal.accent_deep,
        );
    }
    let knob_x = rect.x + fill_w;
    renderer.fill_radial_glow(
        knob_x,
        cy,
        12.0 * s * ks,
        12.0 * s * ks,
        pal.accent.with_alpha(pal.accent.a * 0.32),
        pal.accent.with_alpha(0.0),
    );
    renderer.fill_circle(knob_x, cy, 8.0 * s * ks, pal.text);
    renderer.fill_circle(knob_x, cy, 4.5 * s * ks, pal.accent);
}

fn handle_slider_drag(x: f32) {
    let (hwnd, drag, vr, br, rr, app_rects, worker) = {
        let g = flyout_lock().lock();
        (
            g.hwnd,
            g.dragging,
            g.vol_slider_rect,
            g.bright_slider_rect,
            g.radio_slider_rect,
            g.app_slider_rects.clone(),
            g.worker.clone(),
        )
    };
    match drag {
        DragSlider::Volume if vr.w > 1.0 => {
            let frac = ((x - vr.x) / vr.w).clamp(0.0, 1.0);
            let pct = (frac * 100.0).round() as u8;
            {
                let mut g = flyout_lock().lock();
                g.snapshot.audio.volume_pct = pct;
                if pct > 0 {
                    g.snapshot.audio.muted = false;
                }
                g.anim.slider_vol.snap_to(frac);
            }
            if let Some(w) = worker {
                w.set_volume_drag(frac);
            }
            invalidate_flyout(hwnd);
        }
        DragSlider::RadioVolume if rr.w > 1.0 => {
            let frac = ((x - rr.x) / rr.w).clamp(0.0, 1.0);
            let pct = (frac * 100.0).round() as u8;
            {
                flyout_lock().lock().snapshot.radio.volume_pct = pct;
            }
            if let Some(w) = worker {
                w.send(SysCmd::RadioSetVolume(pct));
            }
            invalidate_flyout(hwnd);
        }
        DragSlider::Brightness if br.w > 1.0 => {
            let frac = ((x - br.x) / br.w).clamp(0.0, 1.0);
            let pct = (frac * 100.0).round() as u8;
            {
                let mut g = flyout_lock().lock();
                g.snapshot.brightness_pct = Some(pct);
                g.anim.slider_bright.snap_to(frac);
            }
            if let Some(w) = worker {
                w.set_brightness_drag(hwnd, pct);
            }
            invalidate_flyout(hwnd);
        }
        DragSlider::AppSession(pid) => {
            if let Some((_, rect)) = app_rects.iter().find(|(p, _)| *p == pid) {
                if rect.w > 1.0 {
                    let frac = ((x - rect.x) / rect.w).clamp(0.0, 1.0);
                    let pct = (frac * 100.0).round() as u8;
                    {
                        let mut g = flyout_lock().lock();
                        if let Some(s) = g.audio_sessions.iter_mut().find(|a| a.pid == pid) {
                            s.volume_pct = pct;
                            if pct > 0 {
                                s.muted = false;
                            }
                        }
                    }
                    if let Some(w) = worker {
                        w.set_app_session_drag(pid, frac);
                    }
                    invalidate_flyout(hwnd);
                }
            }
        }
        _ => {}
    }
}

fn switch_qs_page(hwnd: HWND, page: QuickSettingsPage, forward: bool) {
    let smooth = {
        let mut g = flyout_lock().lock();
        g.qs_page = page;
        g.hover_idx = None;
        g.anim.scroll_y.snap_to(0.0);
        g.scroll_max = 0.0;
        g.scroll_content_h = 0.0;
        let sm = g.cfg.smooth_animations;
        if sm {
            let from = if forward { 1.0 } else { -1.0 };
            g.anim.page_slide.snap_to(from);
            g.anim.page_slide.animate_to(0.0, 180.0);
            g.last_anim_tick = Some(Instant::now());
        } else {
            g.anim.page_slide.snap_to(0.0);
        }
        sm
    };
    if smooth {
        start_anim_timer(hwnd);
    }
    invalidate_flyout(hwnd);
}

fn execute_flyout_action(action: FlyoutAction) {
    let (hwnd, bar_hwnd, cfg, snapshot, worker, tray) = {
        let g = flyout_lock().lock();
        (
            g.hwnd,
            g.bar_hwnd,
            g.cfg.clone(),
            g.snapshot.clone(),
            g.worker.clone(),
            g.tray.clone(),
        )
    };
    match action {
        FlyoutAction::QsBackMain => {
            switch_qs_page(hwnd, QuickSettingsPage::Main, false);
            if let Some(w) = worker {
                w.send(SysCmd::RefreshQuickSettingsSnapshot(hwnd.0 as isize));
            }
        }
        FlyoutAction::ToggleWifiRadio => {
            {
                let mut g = flyout_lock().lock();
                if g.snapshot.wifi.available {
                    let next = !(g.snapshot.wifi.connected || g.snapshot.wifi.radio_on);
                    g.snapshot.wifi.radio_on = next;
                    if !next {
                        g.snapshot.wifi.connected = false;
                    }
                }
            }
            if let Some(w) = worker {
                w.send(SysCmd::ToggleWifi);
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::OpenWifiPage => {
            {
                let mut g = flyout_lock().lock();
                g.wifi_tab = WifiTab::Available;
                g.anim.scroll_y.snap_to(0.0);
            }
            switch_qs_page(hwnd, QuickSettingsPage::Wifi, true);
            if let Some(w) = worker {
                w.send(SysCmd::LoadWifiNetworks { rescan: false });
            }
        }
        FlyoutAction::SelectWifiTab(tab) => {
            {
                let mut g = flyout_lock().lock();
                g.wifi_tab = tab;
                g.anim.scroll_y.snap_to(0.0);
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::RefreshWifiNetworks => {
            if let Some(w) = worker {
                w.send(SysCmd::LoadWifiNetworks { rescan: true });
            }
        }
        FlyoutAction::OpenLocationSettings => {
            hide_flyout();
            sys_info::open_location_settings();
        }
        FlyoutAction::OpenWifiSettings => {
            hide_flyout();
            sys_info::open_wifi_settings();
        }
        FlyoutAction::ConnectWifi(ssid) => {
            if let Some(w) = worker {
                w.send(SysCmd::ConnectWifi(ssid));
            }
        }
        FlyoutAction::DisconnectWifi => {
            {
                let mut g = flyout_lock().lock();
                g.snapshot.wifi.connected = false;
            }
            if let Some(w) = worker {
                w.send(SysCmd::DisconnectWifi);
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::ToggleBluetoothRadio => {
            {
                let mut g = flyout_lock().lock();
                g.snapshot.bluetooth_on = !g.snapshot.bluetooth_on;
            }
            if let Some(w) = worker {
                w.send(SysCmd::ToggleBluetooth);
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::OpenBluetoothPage => {
            switch_qs_page(hwnd, QuickSettingsPage::Bluetooth, true);
            if let Some(w) = worker {
                w.send(SysCmd::LoadBluetoothDevices);
            }
        }
        FlyoutAction::RefreshBluetoothDevices => {
            if let Some(w) = worker {
                w.send(SysCmd::LoadBluetoothDevices);
            }
        }
        FlyoutAction::ToggleBluetoothDevice { address, connect } => {
            {
                let mut g = flyout_lock().lock();
                g.busy_bt_address = Some(address);
            }
            if let Some(w) = worker {
                w.send(SysCmd::ToggleBluetoothDevice { address, connect });
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::OpenBluetoothSettings => {
            hide_flyout();
            sys_info::open_bluetooth_settings();
        }
        FlyoutAction::ToggleAirplaneInPlace => {
            {
                let mut g = flyout_lock().lock();
                g.snapshot.airplane_mode = !g.snapshot.airplane_mode;
            }
            if let Some(w) = worker {
                w.send(SysCmd::ToggleAirplane);
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::CyclePowerMode => {
            let next = snapshot.power_mode.unwrap_or(PowerMode::Balanced).next();
            {
                let mut g = flyout_lock().lock();
                g.snapshot.power_mode = Some(next);
            }
            if let Some(w) = worker {
                w.send(SysCmd::CyclePowerMode);
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::ToggleNightLight => {
            {
                let mut g = flyout_lock().lock();
                g.snapshot.night_light_on = !g.snapshot.night_light_on;
            }
            if let Some(w) = worker {
                w.send(SysCmd::ToggleNightLight);
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::ToggleTheme => {
            let cur_preset = load_shared_theme_preset().unwrap_or_default();
            let new_mode = toggle_windows_theme_mode();
            if !matches!(
                cur_preset,
                ThemePreset::AdaptiveLiquidGlass
                    | ThemePreset::OriginalFluentMica
                    | ThemePreset::VisionFrostedGlass
            ) {
                let next_preset = match new_mode {
                    ThemeMode::Dark => ThemePreset::AdaptiveLiquidGlass,
                    ThemeMode::Light => ThemePreset::CatppuccinLatte,
                };
                let _ = save_shared_theme_preset(next_preset);
                broadcast_winlite_theme_changed();
            }
            let preset = load_shared_theme_preset().unwrap_or_default();
            let (sys_mode, accent) = crate::win_util::read_system_theme_and_accent();
            let pal = TaskbarPalette::from_preset(preset, sys_mode, accent);
            {
                let mut g = flyout_lock().lock();
                g.active_preset = preset;
                g.palette = pal;
            }
            unsafe {
                let _ = PostMessageW(
                    bar_hwnd,
                    WM_APP_FLYOUT_COMMAND,
                    WPARAM(CMD_THEME_CHANGED),
                    LPARAM(0),
                );
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::ToggleHotspotInPlace => {
            {
                let mut g = flyout_lock().lock();
                g.snapshot.hotspot_on = !g.snapshot.hotspot_on;
            }
            if let Some(w) = worker {
                w.send(SysCmd::ToggleHotspot);
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::OpenThemesPage => {
            let cur = load_shared_theme_preset().unwrap_or_default();
            {
                flyout_lock().lock().active_preset = cur;
            }
            switch_qs_page(hwnd, QuickSettingsPage::Themes, true);
        }
        FlyoutAction::SelectThemePreset(preset) => {
            let _ = save_shared_theme_preset(preset);
            broadcast_winlite_theme_changed();
            let (sys_mode, accent) = crate::win_util::read_system_theme_and_accent();
            let pal = TaskbarPalette::from_preset(preset, sys_mode, accent);
            {
                let mut g = flyout_lock().lock();
                g.active_preset = preset;
                g.palette = pal;
            }
            unsafe {
                let _ = PostMessageW(
                    bar_hwnd,
                    WM_APP_FLYOUT_COMMAND,
                    WPARAM(CMD_THEME_CHANGED),
                    LPARAM(0),
                );
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::OpenProjectPage => {
            switch_qs_page(hwnd, QuickSettingsPage::Project, true);
        }
        FlyoutAction::ApplyDisplayTopology(topo) => {
            if let Some(w) = worker {
                w.send(SysCmd::ApplyDisplayTopology(topo));
            }
        }
        FlyoutAction::OpenAudioPage => {
            switch_qs_page(hwnd, QuickSettingsPage::Audio, true);
            if let Some(w) = worker {
                w.send(SysCmd::LoadAudioSessions);
            }
        }
        FlyoutAction::ToggleAppSessionMute(pid) => {
            {
                let mut g = flyout_lock().lock();
                if let Some(s) = g.audio_sessions.iter_mut().find(|a| a.pid == pid) {
                    s.muted = !s.muted;
                }
            }
            if let Some(w) = worker {
                w.send(SysCmd::ToggleAppSessionMute(pid));
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::AppSessionSlider(_) => {}
        FlyoutAction::OpenSettingsApp => {
            hide_flyout();
            shell_open("ms-settings:", "");
        }
        FlyoutAction::ToggleMute => {
            {
                let mut g = flyout_lock().lock();
                g.snapshot.audio.muted = !g.snapshot.audio.muted;
            }
            if let Some(w) = worker {
                w.send(SysCmd::ToggleMute);
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::VolumeSlider | FlyoutAction::BrightnessSlider => {}
        FlyoutAction::ToggleDnd => {
            let next_dnd = {
                let mut g = flyout_lock().lock();
                g.dnd_enabled = !g.dnd_enabled;
                g.dnd_enabled
            };
            if let Some(w) = worker {
                w.send(SysCmd::SetDnd(next_dnd));
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::ClearNotifications => {
            {
                let mut g = flyout_lock().lock();
                g.notifications.clear();
                g.anim.scroll_y.snap_to(0.0);
                g.scroll_max = 0.0;
            }
            if let Some(w) = worker {
                w.send(SysCmd::ClearNotifications);
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::DismissNotification { id, winrt_id } => {
            {
                let mut g = flyout_lock().lock();
                g.notifications.retain(|n| n.id != id);
            }
            if let Some(w) = worker {
                w.send(SysCmd::DismissNotification { id, winrt_id });
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::FocusNotificationApp(app_name) => {
            let needle = app_name.trim().to_ascii_lowercase();
            let target_hwnd = if needle.is_empty() {
                None
            } else {
                let g = flyout_lock().lock();
                g.items
                    .iter()
                    .find(|it| {
                        !it.windows.is_empty()
                            && (it.name.to_ascii_lowercase().contains(&needle)
                                || needle.contains(&it.name.to_ascii_lowercase())
                                || it.key.to_ascii_lowercase().contains(&needle))
                    })
                    .and_then(|it| it.primary_hwnd())
            };
            if let Some(target) = target_hwnd {
                hide_flyout();
                window_tracker::activate_or_toggle_window(target, false, false);
            }
        }
        FlyoutAction::CalToggleCollapse => {
            let (smooth, snap_geom) = {
                let mut g = flyout_lock().lock();
                g.calendar_collapsed = !g.calendar_collapsed;
                let tgt = if g.calendar_collapsed { 0.0 } else { 1.0 };
                let sm = g.cfg.smooth_animations;
                if sm {
                    g.anim.calendar_expand.animate_to(tgt, 200.0);
                    g.last_anim_tick = Some(Instant::now());
                    (true, None)
                } else {
                    g.anim.calendar_expand.snap_to(tgt);
                    let s = g.scale;
                    let w_px = g.width.round() as i32;
                    let h_px = (calendar_height_dip(tgt) * s).round() as i32;
                    let new_y = compute_flyout_y(g.anchor_bar_rect, g.position, h_px, s);
                    g.height = h_px as f32;
                    g.target_y = new_y;
                    g.last_applied_y = new_y;
                    (false, Some((g.target_x, new_y, w_px, h_px)))
                }
            };
            if smooth {
                start_anim_timer(hwnd);
            } else if let Some((x, y, w_px, h_px)) = snap_geom {
                update_cached_flyout_rect(x, y, w_px, h_px);
                resize_flyout_renderer(w_px.max(1) as u32, h_px.max(1) as u32);
                unsafe {
                    let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w_px, h_px, SWP_NOACTIVATE);
                }
            }
            invalidate_flyout(hwnd);
        }
        FlyoutAction::CalPrevMonth => {
            let mut g = flyout_lock().lock();
            let (ny, nm) = prev_month(g.cal_year, g.cal_month);
            g.cal_year = ny;
            g.cal_month = nm;
            drop(g);
            invalidate_flyout(hwnd);
        }
        FlyoutAction::CalNextMonth => {
            let mut g = flyout_lock().lock();
            let (ny, nm) = next_month(g.cal_year, g.cal_month);
            g.cal_year = ny;
            g.cal_month = nm;
            drop(g);
            invalidate_flyout(hwnd);
        }
        FlyoutAction::CalToday => {
            let lt = unsafe { GetLocalTime() };
            let mut g = flyout_lock().lock();
            g.cal_year = lt.wYear as i32;
            g.cal_month = lt.wMonth as u32;
            drop(g);
            invalidate_flyout(hwnd);
        }
        FlyoutAction::FocusStepMins(delta) => {
            let mut g = flyout_lock().lock();
            g.focus_timer.step_mins(delta);
            drop(g);
            invalidate_flyout(hwnd);
        }
        FlyoutAction::FocusToggle => {
            let mut g = flyout_lock().lock();
            g.focus_timer.toggle();
            drop(g);
            invalidate_flyout(hwnd);
        }
        FlyoutAction::FocusReset => {
            let mut g = flyout_lock().lock();
            g.focus_timer.reset();
            drop(g);
            invalidate_flyout(hwnd);
        }
        FlyoutAction::FocusWindow(target_hwnd) => {
            hide_flyout();
            window_tracker::activate_or_toggle_window(target_hwnd, false, false);
        }
        FlyoutAction::CloseWindow(target_hwnd) => {
            {
                let mut g = flyout_lock().lock();
                    if let Some(pos) = g.tv_windows.iter().position(|w| w.hwnd == target_hwnd) {
                        let did = g.tv_windows[pos].desktop_id;
                        g.tv_windows.remove(pos);
                        if let Some(id) = did {
                            if let Some(d) = g.vd_snapshot.desktops.iter_mut().find(|d| d.id == id) {
                                d.window_count = d.window_count.saturating_sub(1);
                            }
                        }
                    }
                    g.alt_tab_windows.retain(|w| w.hwnd != target_hwnd);
                    if !g.alt_tab_windows.is_empty() && g.alt_tab_selected >= g.alt_tab_windows.len() {
                        g.alt_tab_selected = g.alt_tab_windows.len() - 1;
                    }
                for it in &mut g.items {
                    it.windows.retain(|w| w.hwnd != target_hwnd);
                }
            }
            window_tracker::close_window(target_hwnd);
            invalidate_flyout(hwnd);
            unsafe {
                let _ = SetTimer(hwnd, TIMER_TASKVIEW_REFRESH, 240, None);
                let _ = PostMessageW(
                    bar_hwnd,
                    WM_APP_FLYOUT_COMMAND,
                    WPARAM(CMD_REFRESH_WINDOWS),
                    LPARAM(0),
                );
            }
        }
        FlyoutAction::DesktopPrev => {
            let cur = flyout_lock().lock().vd_snapshot.current_idx;
            if cur > 0 {
                window_tracker::switch_to_desktop_step(cur, cur - 1);
                unsafe {
                    let _ = SetTimer(hwnd, TIMER_TASKVIEW_REFRESH, 220, None);
                }
            }
        }
        FlyoutAction::DesktopNext => {
            let (cur, len) = {
                let g = flyout_lock().lock();
                (g.vd_snapshot.current_idx, g.vd_snapshot.desktops.len())
            };
            if cur + 1 < len {
                window_tracker::switch_to_desktop_step(cur, cur + 1);
                unsafe {
                    let _ = SetTimer(hwnd, TIMER_TASKVIEW_REFRESH, 220, None);
                }
            }
        }
        FlyoutAction::DesktopNew => {
            window_tracker::create_new_desktop();
            unsafe {
                let _ = SetTimer(hwnd, TIMER_TASKVIEW_REFRESH, 260, None);
            }
        }
        FlyoutAction::DesktopSwitch(target_idx) => {
            let cur = flyout_lock().lock().vd_snapshot.current_idx;
            hide_flyout();
            if target_idx != cur {
                window_tracker::switch_to_desktop_step(cur, target_idx);
            }
        }
        FlyoutAction::DesktopClose(target_idx) => {
            let (cur, len) = {
                let g = flyout_lock().lock();
                (g.vd_snapshot.current_idx, g.vd_snapshot.desktops.len())
            };
            if len > 1 {
                window_tracker::close_desktop_at(cur, target_idx);
                unsafe {
                    let _ = SetTimer(hwnd, TIMER_TASKVIEW_REFRESH, 320, None);
                }
            }
        }
        FlyoutAction::MoveWindowNextDesktop {
            hwnd: target_hwnd,
            current_desktop_idx,
        } => {
            let next_desk = {
                let g = flyout_lock().lock();
                let len = g.vd_snapshot.desktops.len();
                if len > 1 {
                    let nidx = (current_desktop_idx + 1) % len;
                    g.vd_snapshot.desktops.get(nidx).map(|d| (nidx, d.id))
                } else {
                    None
                }
            };
            if let Some((nidx, next_id)) = next_desk {
                if window_tracker::move_window_to_desktop(target_hwnd, next_id) {
                    {
                        let mut g = flyout_lock().lock();
                        if let Some(w) = g.tv_windows.iter_mut().find(|w| w.hwnd == target_hwnd) {
                            w.desktop_id = Some(next_id);
                        }
                        let ids: Vec<[u8; 16]> = g.vd_snapshot.desktops.iter().map(|d| d.id).collect();
                        for (idx, id) in ids.into_iter().enumerate() {
                            let c = g.tv_windows.iter().filter(|w| w.desktop_id == Some(id)).count();
                            g.vd_snapshot.desktops[idx].window_count = c;
                        }
                        let _ = nidx;
                    }
                    invalidate_flyout(hwnd);
                    unsafe {
                        let _ = SetTimer(hwnd, TIMER_TASKVIEW_REFRESH, 150, None);
                        let _ = PostMessageW(
                            bar_hwnd,
                            WM_APP_FLYOUT_COMMAND,
                            WPARAM(CMD_REFRESH_WINDOWS),
                            LPARAM(0),
                        );
                    }
                }
            }
        }
        FlyoutAction::LaunchGroupNew(key) => {
            let target = {
                let g = flyout_lock().lock();
                g.items
                    .iter()
                    .find(|i| i.key == key)
                    .and_then(|i| {
                        i.pinned
                            .as_ref()
                            .map(|p| (p.target.clone(), p.args.clone()))
                            .or_else(|| {
                                i.windows
                                    .first()
                                    .map(|w| (w.exe_path.clone(), String::new()))
                            })
                    })
            };
            hide_flyout();
            if let Some((t, a)) = target {
                crate::win_util::launch_app(&t, &a, &cfg);
            }
        }
        FlyoutAction::SelectKeyboard(hkl) => {
            hide_flyout();
            sys_info::switch_keyboard_layout(hkl);
        }
        FlyoutAction::MediaPrev => {
            let is_radio = {
                let g = flyout_lock().lock();
                effective_media_status(&g.snapshot.media, &g.snapshot.radio).1
            };
            if let Some(w) = worker {
                if is_radio {
                    w.send(SysCmd::RadioPrevStation);
                } else {
                    w.send(SysCmd::MediaPrev);
                }
            }
        }
        FlyoutAction::MediaPlayPause => {
            let is_radio = {
                let mut g = flyout_lock().lock();
                let (eff, is_r) = effective_media_status(&g.snapshot.media, &g.snapshot.radio);
                if is_r {
                    let next = !(g.snapshot.radio.is_playing
                        || g.snapshot.radio.is_buffering
                        || g.snapshot.radio.is_reconnecting);
                    g.snapshot.radio.is_playing = next;
                    g.snapshot.radio.is_buffering = next;
                    g.snapshot.radio.is_reconnecting = false;
                } else if eff.active {
                    g.snapshot.media.is_playing = !g.snapshot.media.is_playing;
                } else {
                    g.snapshot.radio.active_station = Some(0);
                    g.snapshot.radio.is_playing = true;
                    g.snapshot.radio.is_buffering = true;
                    g.snapshot.radio.is_reconnecting = false;
                    g.snapshot.radio.error.clear();
                    invalidate_flyout(hwnd);
                    drop(g);
                    if let Some(w) = worker {
                        w.send(SysCmd::RadioPlayStation(0));
                    }
                    return;
                }
                is_r
            };
            invalidate_flyout(hwnd);
            if let Some(w) = worker {
                if is_radio {
                    w.send(SysCmd::RadioTogglePlayPause);
                } else {
                    w.send(SysCmd::MediaPlayPause);
                }
            }
        }
        FlyoutAction::MediaNext => {
            let is_radio = {
                let g = flyout_lock().lock();
                effective_media_status(&g.snapshot.media, &g.snapshot.radio).1
            };
            if let Some(w) = worker {
                if is_radio {
                    w.send(SysCmd::RadioNextStation);
                } else {
                    w.send(SysCmd::MediaNext);
                }
            }
        }
        FlyoutAction::MediaFocusApp => {
            let target_hwnd = {
                let g = flyout_lock().lock();
                let src_aumid = g.snapshot.media.source_aumid.trim().to_ascii_lowercase();
                let src_app = g.snapshot.media.source_app.trim().to_ascii_lowercase();
                g.items
                    .iter()
                    .flat_map(|i| i.windows.iter())
                    .find(|w| {
                        if !src_aumid.is_empty() {
                            if let Some(wa) = w.aumid.as_deref() {
                                if wa.eq_ignore_ascii_case(&src_aumid) {
                                    return true;
                                }
                            }
                            if w.app_key.eq_ignore_ascii_case(&src_aumid) {
                                return true;
                            }
                        }
                        if !src_app.is_empty() {
                            if w.app_key.contains(&src_app) {
                                return true;
                            }
                            let stem = w
                                .exe_path
                                .rsplit(['\\', '/'])
                                .next()
                                .unwrap_or("")
                                .to_ascii_lowercase();
                            if stem.starts_with(&src_app) {
                                return true;
                            }
                        }
                        false
                    })
                    .map(|w| w.hwnd)
            };
            if let Some(h) = target_hwnd {
                hide_flyout();
                window_tracker::activate_or_toggle_window(h, false, false);
            }
        }
        FlyoutAction::RadioSelectStation(idx) => {
            let same_active = {
                let mut g = flyout_lock().lock();
                let same = g.snapshot.radio.active_station == Some(idx);
                if same {
                    let next = !(g.snapshot.radio.is_playing
                        || g.snapshot.radio.is_buffering
                        || g.snapshot.radio.is_reconnecting);
                    g.snapshot.radio.is_playing = next;
                    g.snapshot.radio.is_buffering = next;
                    g.snapshot.radio.is_reconnecting = false;
                    g.snapshot.radio.error.clear();
                } else {
                    g.snapshot.radio.active_station = Some(idx);
                    g.snapshot.radio.is_playing = true;
                    g.snapshot.radio.is_buffering = true;
                    g.snapshot.radio.is_reconnecting = false;
                    g.snapshot.radio.error.clear();
                }
                same
            };
            invalidate_flyout(hwnd);
            if let Some(w) = worker {
                if same_active {
                    w.send(SysCmd::RadioTogglePlayPause);
                } else {
                    w.send(SysCmd::RadioPlayStation(idx));
                }
            }
        }
        FlyoutAction::RadioStop => {
            {
                let mut g = flyout_lock().lock();
                g.snapshot.radio.active_station = None;
                g.snapshot.radio.is_playing = false;
                g.snapshot.radio.is_buffering = false;
                g.snapshot.radio.is_reconnecting = false;
                g.snapshot.radio.error.clear();
            }
            invalidate_flyout(hwnd);
            if let Some(w) = worker {
                w.send(SysCmd::RadioStop);
            }
        }
        FlyoutAction::RadioVolumeSlider => {}
        FlyoutAction::ActivateTrayApp(entry) => {
            let mut cursor = POINT::default();
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor);
            }
            hide_flyout();
            if let Some(t) = tray {
                let _ = t.dispatch_click(bar_hwnd, &entry, TrayClickKind::Left, cursor);
            } else {
                sys_info::activate_tray_app(entry.running_pid, &entry.exe_path);
            }
        }
    }
}

fn handle_tray_right_click(hwnd: HWND, x: f32, y: f32) {
    let (entry_opt, tray, bar_hwnd, preset, sys_mode, mut prefs) = {
        let g = flyout_lock().lock();
        if !matches!(g.kind, FlyoutKind::TrayOverflow) {
            return;
        }
        let ent = g
            .tray_icon_rects
            .iter()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, e)| e.clone());
        (
            ent,
            g.tray.clone(),
            g.bar_hwnd,
            g.active_preset,
            g.palette.mode,
            g.tray_prefs.clone(),
        )
    };

    let mut cursor = POINT::default();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor);
    }

    // Right-click on empty space inside TrayOverflow: tiny 1-item menu for native Windows tray.
    let Some(entry) = entry_opt else {
        const ID_NATIVE_EMPTY: usize = 10;
        let (_, accent_rgb) = crate::win_util::read_system_theme_and_accent();
        let items = [MenuItem::action(ID_NATIVE_EMPTY, "Open native Windows tray").with_glyph("\u{E70E}")];
        {
            flyout_lock().lock().in_context_menu = true;
            set_flyout_in_menu(true);
        }
        let choice = unsafe {
            show_popup_menu(
                hwnd,
                cursor,
                MenuAlign::BottomLeft,
                preset,
                sys_mode,
                accent_rgb,
                &items,
            )
        };
        {
            flyout_lock().lock().in_context_menu = false;
            set_flyout_in_menu(false);
        }
        if choice == Some(ID_NATIVE_EMPTY) {
            hide_flyout();
            unsafe {
                let _ = PostMessageW(
                    bar_hwnd,
                    WM_APP_FLYOUT_COMMAND,
                    WPARAM(CMD_PEEK_NATIVE_TRAY),
                    LPARAM(0),
                );
            }
        } else if choice.is_none() {
            let mut pt = POINT::default();
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
            }
            if !point_in_rect_atomics(pt, &FLYOUT_RECT_L, &FLYOUT_RECT_T, &FLYOUT_RECT_R, &FLYOUT_RECT_B) {
                hide_flyout();
            }
        }
        return;
    };

    let Some(t) = tray else {
        return;
    };

    let shift_held = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0 };
    let menu_entry = if shift_held {
        entry
    } else if entry.source == rust_taskbar::model::TrayEntrySource::Server {
        {
            let mut g = flyout_lock().lock();
            g.in_context_menu = true;
            g.tray_menu_owner_pid = entry.running_pid;
            g.tray_menu_started = Some(Instant::now());
        }
        set_flyout_in_menu(true);
        unsafe {
            let _ = SetTimer(hwnd, TIMER_TRAY_MENU_WATCH, 120, None);
        }
        let _ = t.dispatch_click(bar_hwnd, &entry, TrayClickKind::Right, cursor);
        return;
    } else {
        match t.dispatch_click(bar_hwnd, &entry, TrayClickKind::Right, cursor) {
            TrayClickOutcome::Handled => {
                hide_flyout();
                return;
            }
            TrayClickOutcome::ShowContextMenu(ent) => ent,
        }
    };

    let (_, accent_rgb) = crate::win_util::read_system_theme_and_accent();
    let is_promoted = prefs
        .is_promoted_override(&menu_entry.key)
        .unwrap_or(menu_entry.is_promoted);
    let pin_label = if is_promoted {
        "Unpin from taskbar"
    } else {
        "Pin to taskbar"
    };

    const ID_OPEN: usize = 1;
    const ID_PIN: usize = 2;
    const ID_NATIVE: usize = 3;
    const ID_QUIT: usize = 4;

    let items = [
        MenuItem::header(menu_entry.name.clone()),
        MenuItem::separator(),
        MenuItem::action(ID_OPEN, "Open / Restore").with_glyph("\u{E8A7}"),
        MenuItem::action(ID_PIN, pin_label).with_glyph("\u{E718}"),
        MenuItem::action(ID_NATIVE, "Open native tray").with_glyph("\u{E70E}"),
        MenuItem::separator(),
        MenuItem::action(ID_QUIT, "Quit")
            .with_glyph("\u{E711}")
            .with_danger(true),
    ];

    {
        flyout_lock().lock().in_context_menu = true;
        set_flyout_in_menu(true);
    }
    let choice = unsafe {
        show_popup_menu(
            hwnd,
            cursor,
            MenuAlign::BottomLeft,
            preset,
            sys_mode,
            accent_rgb,
            &items,
        )
    };
    {
        flyout_lock().lock().in_context_menu = false;
        set_flyout_in_menu(false);
    }

    match choice {
        Some(ID_OPEN) => {
            hide_flyout();
            let _ = t.dispatch_click(bar_hwnd, &menu_entry, TrayClickKind::Left, cursor);
        }
        Some(ID_PIN) => {
            prefs.set_promoted(&menu_entry.key, !is_promoted);
            save_tray_prefs(&prefs);
            {
                flyout_lock().lock().tray_prefs = prefs;
            }
            unsafe {
                let _ = PostMessageW(
                    bar_hwnd,
                    WM_APP_FLYOUT_COMMAND,
                    WPARAM(CMD_TRAY_PREFS_CHANGED),
                    LPARAM(0),
                );
            }
            on_flyout_tray_updated();
        }
        Some(ID_NATIVE) => {
            hide_flyout();
            unsafe {
                let _ = PostMessageW(
                    bar_hwnd,
                    WM_APP_FLYOUT_COMMAND,
                    WPARAM(CMD_PEEK_NATIVE_TRAY),
                    LPARAM(0),
                );
            }
        }
        Some(ID_QUIT) => {
            TrayManager::close_tray_app(menu_entry.running_pid);
            hide_flyout();
        }
        _ => {
            let mut pt = POINT::default();
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
            }
            if !point_in_rect_atomics(pt, &FLYOUT_RECT_L, &FLYOUT_RECT_T, &FLYOUT_RECT_R, &FLYOUT_RECT_B) {
                hide_flyout();
            }
        }
    }
}

unsafe extern "system" fn flyout_wnd_proc(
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
            resize_flyout_renderer(w, h);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
            let _ = windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps);
            paint_flyout(hwnd);
            let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_APP_FLYOUT_HIDE => {
            if wparam.0 == FLYOUT_OPEN_GEN.load(Ordering::Acquire) as usize {
                let in_menu = flyout_lock().lock().in_context_menu;
                if !in_menu {
                    hide_flyout();
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                let in_menu = flyout_lock().lock().in_context_menu;
                if !in_menu {
                    hide_flyout();
                }
            } else {
                {
                    let mut g = flyout_lock().lock();
                    g.in_context_menu = false;
                    g.tray_menu_owner_pid = None;
                    g.tray_menu_started = None;
                }
                set_flyout_in_menu(false);
                let _ = KillTimer(hwnd, TIMER_TRAY_MENU_WATCH);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == 0x1B {
                // VK_ESCAPE
                hide_flyout();
            } else {
                let is_tv = {
                    let g = flyout_lock().lock();
                    g.visible && matches!(g.kind, FlyoutKind::TaskView)
                };
                if is_tv {
                    match vk {
                        0x25 => execute_flyout_action(FlyoutAction::DesktopPrev), // VK_LEFT
                        0x27 => execute_flyout_action(FlyoutAction::DesktopNext), // VK_RIGHT
                        _ => {}
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_FLYOUT_TICK => {
                    let cal_vis = {
                        let g = flyout_lock().lock();
                        g.visible && matches!(g.kind, FlyoutKind::Calendar)
                    };
                    if cal_vis {
                        invalidate_flyout(hwnd);
                    }
                }
                TIMER_ANIM => {
                    step_animations(hwnd);
                }
                TIMER_IDLE_TRIM => {
                    let _ = KillTimer(hwnd, TIMER_IDLE_TRIM);
                    if release_flyout_renderer_if_hidden() {
                        trim_working_set();
                    }
                }
                TIMER_TASKVIEW_REFRESH => {
                    let _ = KillTimer(hwnd, TIMER_TASKVIEW_REFRESH);
                    let (vis, bar_hwnd) = {
                        let g = flyout_lock().lock();
                        (g.visible && matches!(g.kind, FlyoutKind::TaskView), g.bar_hwnd)
                    };
                    if vis {
                        refresh_taskview_state();
                        invalidate_flyout(hwnd);
                        if !bar_hwnd.0.is_null() {
                            let _ = PostMessageW(
                                bar_hwnd,
                                WM_APP_FLYOUT_COMMAND,
                                WPARAM(CMD_REFRESH_WINDOWS),
                                LPARAM(0),
                            );
                        }
                    }
                }
                TIMER_TRAY_MENU_WATCH => {
                    let (started, owner_pid, bar_hwnd, bar_rc, vis, in_menu) = {
                        let g = flyout_lock().lock();
                        (
                            g.tray_menu_started,
                            g.tray_menu_owner_pid,
                            g.bar_hwnd,
                            g.anchor_bar_rect,
                            g.visible,
                            g.in_context_menu,
                        )
                    };
                    if !vis || !in_menu {
                        let _ = KillTimer(hwnd, TIMER_TRAY_MENU_WATCH);
                        return LRESULT(0);
                    }
                    let Some(st) = started else {
                        let _ = KillTimer(hwnd, TIMER_TRAY_MENU_WATCH);
                        return LRESULT(0);
                    };
                    let elapsed = st.elapsed();
                    if elapsed > Duration::from_secs(30) {
                        let _ = KillTimer(hwnd, TIMER_TRAY_MENU_WATCH);
                        {
                            let mut g = flyout_lock().lock();
                            g.in_context_menu = false;
                            g.tray_menu_owner_pid = None;
                            g.tray_menu_started = None;
                        }
                        set_flyout_in_menu(false);
                        return LRESULT(0);
                    }
                    if elapsed < Duration::from_millis(450) {
                        return LRESULT(0);
                    }
                    let popup_open = windows::Win32::UI::WindowsAndMessaging::FindWindowW(
                        windows::core::PCWSTR(crate::win_util::to_wide("#32768").as_ptr()),
                        windows::core::PCWSTR::null(),
                    )
                    .map(|h| {
                        !h.0.is_null()
                            && windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(h).as_bool()
                    })
                    .unwrap_or(false);
                    if popup_open {
                        return LRESULT(0);
                    }
                    let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
                    let mut fg_pid = 0u32;
                    if !fg.0.is_null() {
                        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                            fg,
                            Some(&mut fg_pid),
                        );
                    }
                    let fg_is_related = fg.0 == hwnd.0
                        || fg.0 == bar_hwnd.0
                        || owner_pid.map(|p| p == fg_pid).unwrap_or(false);

                    let mut click_outside = false;
                    if windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x01) < 0 {
                        let mut pt = POINT::default();
                        let mut fly_rc = RECT::default();
                        let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
                        let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(
                            hwnd,
                            &mut fly_rc,
                        );
                        let in_fly = pt.x >= fly_rc.left
                            && pt.x < fly_rc.right
                            && pt.y >= fly_rc.top
                            && pt.y < fly_rc.bottom;
                        let in_bar = pt.x >= bar_rc.left
                            && pt.x < bar_rc.right
                            && pt.y >= bar_rc.top
                            && pt.y < bar_rc.bottom;
                        if !in_fly && !in_bar {
                            click_outside = true;
                        }
                    }

                    if !fg_is_related || click_outside {
                        let _ = KillTimer(hwnd, TIMER_TRAY_MENU_WATCH);
                        hide_flyout();
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let px = pt.x as f32;
            let py = pt.y as f32;

            enum WheelOutcome {
                None,
                Redraw,
                StartAnim,
            }
            let outcome = {
                let mut g = flyout_lock().lock();
                if matches!(g.kind, FlyoutKind::Calendar) && g.cal_grid_rect.contains(px, py) {
                    if delta > 0.0 {
                        let (ny, nm) = prev_month(g.cal_year, g.cal_month);
                        g.cal_year = ny;
                        g.cal_month = nm;
                    } else if delta < 0.0 {
                        let (ny, nm) = next_month(g.cal_year, g.cal_month);
                        g.cal_year = ny;
                        g.cal_month = nm;
                    }
                    WheelOutcome::Redraw
                } else if g.scroll_max > 0.0 {
                    let step = -(delta / 120.0) * 48.0 * g.scale;
                    let target = (g.anim.scroll_y.target + step).clamp(0.0, g.scroll_max);
                    if g.cfg.smooth_animations {
                        g.anim.scroll_y.animate_to(target, 140.0);
                        g.last_anim_tick = Some(Instant::now());
                        WheelOutcome::StartAnim
                    } else {
                        g.anim.scroll_y.snap_to(target);
                        WheelOutcome::Redraw
                    }
                } else {
                    WheelOutcome::None
                }
            };
            match outcome {
                WheelOutcome::StartAnim => {
                    start_anim_timer(hwnd);
                    invalidate_flyout(hwnd);
                }
                WheelOutcome::Redraw => invalidate_flyout(hwnd),
                WheelOutcome::None => {}
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let drag = {
                let mut g = flyout_lock().lock();
                if !g.tracking_mouse {
                    g.tracking_mouse = true;
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                }
                g.dragging
            };
            if drag != DragSlider::None {
                handle_slider_drag(x);
                return LRESULT(0);
            }

            let (changed, start_anim) = {
                let mut g = flyout_lock().lock();
                let hit = g.zones.iter().rposition(|z| z.rect.contains(x, y));
                let cal_hit = if matches!(g.kind, FlyoutKind::Calendar) {
                    g.cal_cell_rects.iter().position(|r| r.contains(x, y))
                } else {
                    None
                };
                let slider_hit = if g.vol_slider_rect.contains(x, y) {
                    DragSlider::Volume
                } else if g.bright_slider_rect.contains(x, y) {
                    DragSlider::Brightness
                } else if g.radio_slider_rect.contains(x, y) {
                    DragSlider::RadioVolume
                } else {
                    DragSlider::None
                };
                let hover_changed = hit != g.hover_idx;
                let cal_changed = cal_hit != g.cal_hover_cell;
                let slider_changed = slider_hit != g.hover_slider;
                g.hover_idx = hit;
                g.cal_hover_cell = cal_hit;
                g.hover_slider = slider_hit;

                let mut anim_now = false;
                if slider_changed {
                    let tgt = if slider_hit != DragSlider::None {
                        1.22
                    } else {
                        1.0
                    };
                    if g.cfg.smooth_animations {
                        g.anim.knob_scale.animate_to(tgt, 110.0);
                        g.last_anim_tick = Some(Instant::now());
                        anim_now = true;
                    } else {
                        g.anim.knob_scale.snap_to(tgt);
                    }
                }
                if hover_changed
                    && matches!(g.kind, FlyoutKind::QuickSettings)
                    && g.qs_page == QuickSettingsPage::Main
                    && g.cfg.smooth_animations
                {
                    g.last_anim_tick = Some(Instant::now());
                    anim_now = true;
                }
                (hover_changed || cal_changed || slider_changed, anim_now)
            };
            if start_anim {
                start_anim_timer(hwnd);
            }
            if changed {
                invalidate_flyout(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let start_anim = {
                let mut g = flyout_lock().lock();
                g.tracking_mouse = false;
                g.hover_idx = None;
                g.cal_hover_cell = None;
                let was_slider = g.hover_slider != DragSlider::None;
                g.hover_slider = DragSlider::None;
                if g.dragging == DragSlider::None && was_slider && g.cfg.smooth_animations {
                    g.anim.knob_scale.animate_to(1.0, 110.0);
                    g.last_anim_tick = Some(Instant::now());
                    true
                } else if g.dragging == DragSlider::None {
                    g.anim.knob_scale.snap_to(1.0);
                    false
                } else {
                    false
                }
            };
            if start_anim {
                start_anim_timer(hwnd);
            }
            invalidate_flyout(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let (matched, expand_knob) = {
                let mut g = flyout_lock().lock();
                let found = g
                    .zones
                    .iter()
                    .rev()
                    .find(|z| z.rect.contains(x, y))
                    .map(|z| z.action.clone());
                let mut expand = false;
                match found {
                    Some(FlyoutAction::VolumeSlider) => {
                        g.dragging = DragSlider::Volume;
                        expand = true;
                    }
                    Some(FlyoutAction::BrightnessSlider) => {
                        g.dragging = DragSlider::Brightness;
                        expand = true;
                    }
                    Some(FlyoutAction::RadioVolumeSlider) => {
                        g.dragging = DragSlider::RadioVolume;
                        expand = true;
                    }
                    Some(FlyoutAction::AppSessionSlider(pid)) => {
                        g.dragging = DragSlider::AppSession(pid);
                        expand = true;
                    }
                    _ => {}
                }
                if expand {
                    if g.cfg.smooth_animations {
                        g.anim.knob_scale.animate_to(1.22, 90.0);
                        g.last_anim_tick = Some(Instant::now());
                    } else {
                        g.anim.knob_scale.snap_to(1.22);
                    }
                }
                (found, expand && g.cfg.smooth_animations)
            };
            if expand_knob {
                start_anim_timer(hwnd);
            }
            match matched {
                Some(FlyoutAction::VolumeSlider)
                | Some(FlyoutAction::BrightnessSlider)
                | Some(FlyoutAction::RadioVolumeSlider)
                | Some(FlyoutAction::AppSessionSlider(_)) => {
                    SetCapture(hwnd);
                    handle_slider_drag(x);
                }
                Some(act) => execute_flyout_action(act),
                None => {}
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let found = {
                let g = flyout_lock().lock();
                if matches!(g.kind, FlyoutKind::TrayOverflow) {
                    g.tray_icon_rects
                        .iter()
                        .find(|(r, _)| r.contains(x, y))
                        .map(|(_, e)| (e.clone(), g.tray.clone(), g.bar_hwnd))
                } else {
                    None
                }
            };
            if let Some((entry, Some(tray), bar_hwnd)) = found {
                let mut cursor = POINT::default();
                let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor);
                hide_flyout();
                let _ = tray.dispatch_click(bar_hwnd, &entry, TrayClickKind::DoubleLeft, cursor);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (was_dragging, worker, start_anim) = {
                let mut g = flyout_lock().lock();
                let d = g.dragging != DragSlider::None;
                g.dragging = DragSlider::None;
                let mut anim_now = false;
                if d {
                    let tgt = if g.hover_slider != DragSlider::None {
                        1.22
                    } else {
                        1.0
                    };
                    if g.cfg.smooth_animations {
                        g.anim.knob_scale.animate_to(tgt, 110.0);
                        g.last_anim_tick = Some(Instant::now());
                        anim_now = true;
                    } else {
                        g.anim.knob_scale.snap_to(tgt);
                    }
                }
                (d, g.worker.clone(), anim_now)
            };
            if was_dragging {
                let _ = ReleaseCapture();
                if let Some(w) = worker {
                    w.send(SysCmd::FlushSliders);
                }
                if start_anim {
                    start_anim_timer(hwnd);
                }
                invalidate_flyout(hwnd);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            handle_tray_right_click(hwnd, x, y);
            LRESULT(0)
        }
        WM_DESTROY => {
            clear_alt_tab_thumbnails();
            uninstall_flyout_mouse_hook();
            FLYOUT_VISIBLE.store(false, Ordering::Release);
            set_flyout_in_menu(false);
            FLYOUT_HWND_RAW.store(0, Ordering::Release);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ---------------------------------------------------------------------------
// Non-activating Acrylic Volume / Brightness OSD HUD
// ---------------------------------------------------------------------------

struct OsdState {
    hwnd: HWND,
    palette: TaskbarPalette,
    scale: f32,
    glyph: &'static str,
    label: String,
    percent: u8,
    recreate_retry_pending: bool,
    renderer: Option<D2dRenderer>,
}

unsafe impl Send for OsdState {}

static OSD_STATE: OnceLock<Mutex<OsdState>> = OnceLock::new();

fn osd_lock() -> &'static Mutex<OsdState> {
    OSD_STATE.get_or_init(|| {
        Mutex::new(OsdState {
            hwnd: HWND::default(),
            palette: TaskbarPalette::for_mode(
                ThemeMode::Dark,
                rust_taskbar::theme::DEFAULT_ACCENT_RGB,
            ),
            scale: 1.0,
            glyph: "\u{E767}",
            label: "50%".to_string(),
            percent: 50,
            recreate_retry_pending: false,
            renderer: None,
        })
    })
}

pub fn create_osd_window(palette: TaskbarPalette) -> HWND {
    let class_w = to_wide("RustTaskbarOsdClass");
    let title_w = to_wide("RustTaskbarOsd");
    unsafe {
        let hinst = module_handle();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(osd_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            0,
            0,
            220,
            52,
            None,
            None,
            hinst,
            None,
        )
        .unwrap_or_default();

        apply_acrylic_backdrop(
            hwnd,
            palette.mode,
            palette.backdrop,
            true,
            palette.dwm_border_colorref,
        );
        apply_pill_window_region(hwnd, 224, 52);
        let renderer = D2dRenderer::new(hwnd).ok();
        let mut g = osd_lock().lock();
        g.hwnd = hwnd;
        g.palette = palette;
        g.renderer = renderer;
        hwnd
    }
}

pub fn show_volume_osd(
    anchor_bar_rect: RECT,
    pos: TaskbarPosition,
    scale: f32,
    palette: TaskbarPalette,
    glyph: &'static str,
    percent: u8,
    muted: bool,
) {
    let s = scale.max(0.75);
    let w_px = (224.0 * s).round() as i32;
    let h_px = (52.0 * s).round() as i32;
    let x = anchor_bar_rect.left + ((anchor_bar_rect.right - anchor_bar_rect.left) - w_px) / 2;
    let y = match pos {
        TaskbarPosition::Bottom => anchor_bar_rect.top - h_px - (18.0 * s).round() as i32,
        TaskbarPosition::Top => anchor_bar_rect.bottom + (18.0 * s).round() as i32,
    };

    let hwnd = {
        let mut g = osd_lock().lock();
        g.palette = palette;
        g.scale = s;
        g.glyph = glyph;
        g.percent = if muted { 0 } else { percent.min(100) };
        g.label = if muted {
            "Muted".to_string()
        } else {
            format!("{percent}%")
        };
        g.recreate_retry_pending = false;
        g.hwnd
    };
    resize_osd_renderer(w_px.max(1) as u32, h_px.max(1) as u32);

    if hwnd.0.is_null() {
        return;
    }
    clear_alt_tab_thumbnails();
    apply_acrylic_backdrop(
        hwnd,
        palette.mode,
        palette.backdrop,
        true,
        palette.dwm_border_colorref,
    );
    apply_pill_window_region(hwnd, w_px, h_px);
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
            w_px,
            h_px,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = SetTimer(hwnd, TIMER_OSD_HIDE, 1500, None);
        let _ = InvalidateRect(hwnd, None, false);
    }
}

unsafe extern "system" fn osd_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
            let _ = windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps);
            let (mut renderer, pal, s, glyph, label, pct, prev_retry) = {
                let mut g = osd_lock().lock();
                let Some(r) = g.renderer.take() else {
                    let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
                    return LRESULT(0);
                };
                (
                    r,
                    g.palette,
                    g.scale,
                    g.glyph,
                    g.label.clone(),
                    g.percent,
                    g.recreate_retry_pending,
                )
            };
            let w = (224.0 * s).round();
            let h = (52.0 * s).round();
            let mut recreated = false;
            if renderer.begin_draw().is_ok() {
                renderer.set_use_squircles(pal.use_squircles);
                renderer.clear(Rgba::rgb_u8(0, 0, 0, 0.0));
                let pill = RectF::new(0.5, 0.5, w - 1.0, h - 1.0);
                renderer.draw_liquid_glass_panel(
                    pill,
                    pill.h * 0.5,
                    pal.flyout_top,
                    pal.flyout_bot,
                    pal.sheen_top,
                    pal.rim_top,
                    pal.rim_mid,
                    pal.rim_bot,
                );
                renderer.draw_text(
                    glyph,
                    RectF::new(14.0 * s, 0.0, 26.0 * s, h),
                    16.0 * s,
                    FontKind::Glyph,
                    Align::Center,
                    pal.text,
                    false,
                );
                let track = RectF::new(46.0 * s, 0.0, w - 102.0 * s, h);
                draw_slider(&renderer, track, pct as f32 / 100.0, 1.0, &pal, s);
                renderer.draw_text(
                    &label,
                    RectF::new(w - 52.0 * s, 0.0, 40.0 * s, h),
                    12.0 * s,
                    FontKind::SemiBold,
                    Align::Right,
                    pal.text,
                    false,
                );
                recreated = renderer.end_draw().unwrap_or(false);
            }
            let need_repaint = {
                let mut g = osd_lock().lock();
                g.renderer = Some(renderer);
                if recreated {
                    if !prev_retry {
                        g.recreate_retry_pending = true;
                        true
                    } else {
                        false
                    }
                } else {
                    g.recreate_retry_pending = false;
                    false
                }
            };
            let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
            if need_repaint {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_OSD_HIDE {
                let _ = KillTimer(hwnd, TIMER_OSD_HIDE);
                let _ = ShowWindow(hwnd, SW_HIDE);
                release_osd_renderer();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
