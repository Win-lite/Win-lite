use crate::d2d::{Align, ColorF, D2dRenderer, FontKind, RectF};
use crate::vectors;
use crate::fs_win::{
    clipboard_get_files, clipboard_set_files, copy_text_to_clipboard, create_new_folder,
    delete_paths, drop_files, enumerate_drives, enumerate_wsl_distros, get_memory_usage_mb,
    init_ole, load_embedded_icon, local_utc_offset_secs, open_properties_async,
    open_quicksearch_scoped_async, open_terminal_async, paste_files, quick_access_dirs,
    read_dir_entries, register_drop_target, rename_entry, shell_open_async, start_drag_drop,
    to_wide, trim_working_set, uninit_ole, unregister_drop_target, AsyncIconStore, DropPayload,
    OpDonePayload, WM_EXPLORER_DRAG_LEAVE, WM_EXPLORER_DRAG_OVER, WM_EXPLORER_DROP,
    WM_EXPLORER_ICON_READY, WM_EXPLORER_OP_DONE,
};
use crate::shell_menu;
use parking_lot::Mutex;
use rust_explorer::archive::win::{compress_paths, extract_archive};
use rust_explorer::archive::{archive_stem, is_supported_archive, ArchiveFormat};
use rust_explorer::gesture::{
    step_zoom, GestureAction, GestureTracker, NavAction, WheelAction,
};
use rust_explorer::model::{
    folder_display_name, format_drive_gb, format_size, is_quick_access_pinned, load_quick_access,
    load_session_from_path, move_quick_access, pin_quick_access, rename_quick_access,
    reorder_quick_access, save_quick_access, save_session_to_path, session_file_path,
    unpin_quick_access, DisplayRow, DriveInfo, DualPaneState, FileEntry, GroupBy, IconPixels,
    Location, PaneState, SessionData, SortField, SortOrder, TabState, ViewMode,
};
use rust_explorer::nav::{
    breadcrumb_parts, default_order_for_field, default_view_for_location, go_back, go_forward,
    is_wsl_root, marquee_select_details, marquee_select_grid, maybe_extended_path,
    navigate_history, parent_location, rebuild_filtered_indices, select_range, select_single,
    selected_entries, set_local_utc_offset_secs,
};
use rust_explorer::preview::win::{spawn_preview_load, WM_EXPLORER_PREVIEW_READY};
use rust_explorer::preview::{PreviewData, PreviewKind};
use rust_explorer::theme::{
    self, dwm_window_config, is_theme_setting_change, load_shared_theme_preset,
    parse_colorization_argb, save_shared_theme_preset, BackdropKind, ExplorerPalette, Rgba,
    ThemeMode, ThemePreset, WINLITE_CONFIG_BROADCAST_MSG, WINLITE_THEME_BROADCAST_MSG,
};
use rust_explorer::undo::win::execute_undo;
use rust_explorer::undo::{UndoRecord, UndoStack};
use rust_explorer::watcher::{DirChangeEvent, DirWatcherManager, WM_EXPLORER_DIR_CHANGED};
use rust_explorer::window_state::{
    load_window_state, save_window_state, WindowState, DEFAULT_HEIGHT, DEFAULT_WIDTH, MAX_ZOOM,
    MIN_ZOOM,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::{size_of, transmute, zeroed};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE, DWMWA_BORDER_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromRect,
    ScreenToClient, UpdateWindow, ValidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Ole::DROPEFFECT_NONE;
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F2, VK_F3, VK_F5, VK_HOME, VK_LEFT,
    VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use win_lite_core::popup_menu::{show_popup_menu, MenuAlign, MenuItem};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos,
    GetMessageW, GetWindowPlacement, GetWindowRect, IsIconic, IsZoomed, LoadCursorW, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SendMessageW, SetCursor,
    SetForegroundWindow, SetWindowPos, ShowWindow, TranslateMessage, CS_DBLCLKS, CS_HREDRAW,
    CS_VREDRAW, CW_USEDEFAULT, HWND_BROADCAST, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_SIZEWE, MSG,
    SIZE_MAXIMIZED, SIZE_MINIMIZED, SIZE_RESTORED, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SW_RESTORE, SW_SHOW, SW_SHOWMAXIMIZED, SW_SHOWNORMAL,
    WINDOWPLACEMENT, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_COPYDATA, WM_DESTROY, WM_DPICHANGED,
    WM_DRAWITEM, WM_DWMCOLORIZATIONCOLORCHANGED, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_INITMENUPOPUP,
    WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MEASUREITEM,
    WM_MENUCHAR, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WM_SETICON,
    WM_SETTINGCHANGE, WM_SIZE, WM_SYSKEYDOWN, WNDCLASSW, WPF_RESTORETOMAXIMIZED,
    WS_OVERLAPPEDWINDOW,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_CAPTURECHANGED: u32 = 0x0215;
const WM_THEMECHANGED: u32 = 0x031A;
const WM_MOUSEHWHEEL: u32 = 0x020E;
const WM_XBUTTONDOWN: u32 = 0x020B;
const WM_XBUTTONUP: u32 = 0x020C;
const WM_APPCOMMAND: u32 = 0x0319;
const WM_GESTURE: u32 = 0x0119;

const MK_CONTROL: usize = 0x0008;
const XBUTTON1: u16 = 0x0001;
const XBUTTON2: u16 = 0x0002;
const HTCLIENT: isize = 1;

const APPCOMMAND_BROWSER_BACKWARD: usize = 1;
const APPCOMMAND_BROWSER_FORWARD: usize = 2;
const APPCOMMAND_BROWSER_REFRESH: usize = 3;
const APPCOMMAND_BROWSER_SEARCH: usize = 5;

const VK_BROWSER_BACK: u16 = 0xA6;
const VK_BROWSER_FORWARD: u16 = 0xA7;
const VK_BROWSER_REFRESH: u16 = 0xA8;
const VK_OEM_PLUS: u16 = 0xBB;
const VK_OEM_MINUS: u16 = 0xBD;
const VK_ADD: u16 = 0x6B;
const VK_SUBTRACT: u16 = 0x6D;

const GID_ZOOM: u32 = 3;
const GID_PAN: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy)]
struct GesturePoints {
    x: i16,
    y: i16,
}

#[repr(C)]
struct GestureInfo {
    cb_size: u32,
    dw_flags: u32,
    dw_id: u32,
    hwnd_target: HWND,
    pts_location: GesturePoints,
    dw_instance_id: u32,
    dw_sequence_id: u32,
    ull_arguments: u64,
    cb_extra_args: u32,
}

type FnGetGestureInfo = unsafe extern "system" fn(isize, *mut GestureInfo) -> BOOL;
type FnCloseGestureInfoHandle = unsafe extern "system" fn(isize) -> BOOL;

struct GestureApi {
    get_gesture_info: Option<FnGetGestureInfo>,
    close_gesture_info_handle: Option<FnCloseGestureInfoHandle>,
}

static GESTURE_API: OnceLock<GestureApi> = OnceLock::new();

fn gesture_api() -> &'static GestureApi {
    GESTURE_API.get_or_init(|| unsafe {
        let user32_w = to_wide("user32.dll");
        let Ok(hmod) = GetModuleHandleW(PCWSTR(user32_w.as_ptr())) else {
            return GestureApi {
                get_gesture_info: None,
                close_gesture_info_handle: None,
            };
        };
        let get_fn = GetProcAddress(hmod, PCSTR(b"GetGestureInfo\0".as_ptr()))
            .map(|f| transmute::<_, FnGetGestureInfo>(f));
        let close_fn = GetProcAddress(hmod, PCSTR(b"CloseGestureInfoHandle\0".as_ptr()))
            .map(|f| transmute::<_, FnCloseGestureInfoHandle>(f));
        GestureApi {
            get_gesture_info: get_fn,
            close_gesture_info_handle: close_fn,
        }
    })
}

pub const WINDOW_CLASS_NAME: &str = "RustExplorerWindowClass";
pub const COPYDATA_OPEN_PATH: usize = 0x5245_0001;
pub const COPYDATA_SELECT_PATH: usize = 0x5245_0002;

const TAB_BAR_H: f32 = 38.0;
const NAV_BAR_H: f32 = 46.0;
const CMD_BAR_H: f32 = 40.0;
const STATUS_BAR_H: f32 = 28.0;
const SIDEBAR_W: f32 = 220.0;
const COL_HEADER_H: f32 = 32.0;
const ROW_H: f32 = 30.0;
const SCROLLBAR_W: f32 = 10.0;

const CMD_OPEN: usize = 2001;
const CMD_OPEN_NEW_TAB: usize = 2002;
const CMD_TERMINAL: usize = 2003;
const CMD_QUICKSEARCH: usize = 2004;
const CMD_WINLITE_SETTINGS: usize = 2029;
const CMD_CUT: usize = 2005;
const CMD_COPY: usize = 2006;
const CMD_PASTE: usize = 2007;
const CMD_COPY_PATH: usize = 2008;
const CMD_NEW_FOLDER: usize = 2009;
const CMD_RENAME: usize = 2010;
const CMD_DELETE: usize = 2011;
const CMD_PROPERTIES: usize = 2012;
const CMD_REFRESH: usize = 2013;
const CMD_MORE_OPTIONS: usize = 2014;
const CMD_QUICKLOOK: usize = 2015;
const CMD_EXTRACT: usize = 2016;
const CMD_EXTRACT_HERE: usize = 2017;
const CMD_COMPRESS_ZIP: usize = 2018;
const CMD_COMPRESS_7Z: usize = 2019;
const CMD_COMPRESS_TAR_GZ: usize = 2026;
const CMD_SORT_NAME: usize = 2020;
const CMD_SORT_MODIFIED: usize = 2021;
const CMD_SORT_TYPE: usize = 2022;
const CMD_SORT_SIZE: usize = 2023;
const CMD_SORT_ASC: usize = 2024;
const CMD_SORT_DESC: usize = 2025;
const CMD_GROUP_NONE: usize = 2030;
const CMD_GROUP_NAME: usize = 2031;
const CMD_GROUP_MODIFIED: usize = 2032;
const CMD_GROUP_TYPE: usize = 2033;
const CMD_GROUP_SIZE: usize = 2034;
const CMD_PIN_TO_QUICK_ACCESS: usize = 2040;
const CMD_SB_OPEN_NEW_TAB: usize = 2041;
const CMD_SB_MOVE_UP: usize = 2042;
const CMD_SB_MOVE_DOWN: usize = 2043;
const CMD_SB_RENAME: usize = 2044;
const CMD_SB_UNPIN: usize = 2045;
const CMD_SB_PIN_CURRENT: usize = 2046;
const CMD_SB_RESET_DEFAULTS: usize = 2048;
const PANE_HDR_H: f32 = 28.0;
const THUMB_TILE_W: f32 = 132.0;
const THUMB_TILE_H: f32 = 142.0;
const THUMB_GAP: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextFocus {
    None,
    AddressEdit,
    FilterInput,
    InlineRename,
    SidebarRename,
}

#[derive(Debug, Clone)]
enum HitAction {
    TabSelect(usize),
    TabClose(usize),
    TabNew,
    NavBack,
    NavForward,
    NavUp,
    NavRefresh,
    Breadcrumb(String),
    AddressBox,
    SearchBox,
    CmdNewFolder,
    CmdExtract,
    CmdExtractHere,
    CmdCompressMenu,
    CmdCut,
    CmdCopy,
    CmdPaste,
    CmdRename,
    CmdDelete,
    CmdUndo,
    CmdSortMenu,
    CmdViewMode,
    CmdDualPane,
    CmdToggleHidden,
    CmdSessionToggle,
    CmdTerminal,
    CmdQuickSearch,
    SidebarItem(String),
    SidebarQuickItem(usize, String),
    SidebarPinCurrent,
    SidebarQuickAccessDropZone,
    PaneFocus(usize),
    PaneSplitter,
    ColumnSort(usize, SortField),
    GroupToggle(usize, String),
    DriveCard(usize, usize),
    QuickCard(usize, usize),
    ListRow(usize, usize),
    ScrollbarTrack(usize),
    SettingsToggle,
    ThemeOverlayBackdrop,
    ThemeOverlayModal,
    ThemeSelect(ThemePreset),
    PreviewBackdrop,
    PreviewModal,
}

#[derive(Debug, Clone)]
struct HitRect {
    rect: RECT,
    action: HitAction,
}

#[derive(Debug, Clone)]
struct PaneLayoutInfo {
    bounds: RECT,
    list_bounds: RECT,
    scroll_track_rect: RECT,
    content_total_h: i32,
    content_view_h: i32,
    view_mode: ViewMode,
    row_h: i32,
    name_col_right: i32,
    grid_cols: usize,
    grid_pad: i32,
    grid_tile_w: i32,
    grid_tile_h: i32,
    grid_gap: i32,
}

impl Default for PaneLayoutInfo {
    fn default() -> Self {
        Self {
            bounds: RECT::default(),
            list_bounds: RECT::default(),
            scroll_track_rect: RECT::default(),
            content_total_h: 0,
            content_view_h: 0,
            view_mode: ViewMode::Details,
            row_h: 28,
            name_col_right: 0,
            grid_cols: 1,
            grid_pad: 10,
            grid_tile_w: 136,
            grid_tile_h: 142,
            grid_gap: 10,
        }
    }
}

#[derive(Clone, Debug)]
struct MarqueeState {
    pane: usize,
    anchor_x: i32,
    anchor_content_y: i32,
    curr_x: i32,
    curr_content_y: i32,
    additive: bool,
    base_selected: HashSet<usize>,
    active: bool,
}

#[derive(Clone, Default)]
struct PreviewOverlayState {
    open: bool,
    request_id: u64,
    data: Option<PreviewData>,
    scroll_y: i32,
}

thread_local! {
    static D2D: RefCell<Option<D2dRenderer>> = const { RefCell::new(None) };
    static WATCHER: RefCell<Option<DirWatcherManager>> = const { RefCell::new(None) };
    static TRACKING_LEAVE: RefCell<bool> = const { RefCell::new(false) };
}

struct ExplorerState {
    hwnd_raw: isize,
    panes: DualPaneState,
    drives: Vec<DriveInfo>,
    quick_dirs: Vec<(String, String)>,
    wsl_distros: Vec<String>,
    folder_views: HashMap<String, (SortField, SortOrder, GroupBy)>,
    show_hidden: bool,
    restore_session: bool,
    ephemeral_session: bool,
    icons: Arc<AsyncIconStore>,
    undo_stack: UndoStack,
    preview: PreviewOverlayState,
    focus: TextFocus,
    edit_buf: String,
    edit_cursor: usize,
    rename_target_path: Option<String>,
    sidebar_rename_idx: Option<usize>,
    sidebar_ctx_target: Option<(Option<usize>, Option<String>)>,
    sidebar_rect: RECT,
    sidebar_scroll_y: i32,
    sidebar_content_h: i32,
    sidebar_quick_rects: Vec<RECT>,
    sidebar_drag_candidate: Option<(i32, i32, usize, String)>,
    sidebar_dragging_idx: Option<usize>,
    sidebar_drag_insert_idx: Option<usize>,
    hitboxes: Vec<HitRect>,
    hover_idx: Option<usize>,
    dragging_scrollbar: Option<usize>,
    dragging_splitter: bool,
    split_ratio: f32,
    was_minimized: bool,
    drag_candidate: Option<(i32, i32, usize, usize)>, // (x, y, pane, row)
    drag_pending_collapse: Option<(usize, usize)>,   // (pane, row)
    marquee: Option<MarqueeState>,
    drop_hover_hitbox: Option<usize>,
    drop_hover_pane_bg: Option<usize>,
    pane_layouts: [PaneLayoutInfo; 2],
    status_note: Option<String>,
    theme_preset: ThemePreset,
    theme_mode: ThemeMode,
    palette: ExplorerPalette,
    theme_picker_open: bool,
    theme_picker_scroll: i32,
    last_rclick_pt: Option<POINT>,
    started_at: Instant,
    window_ready: bool,
    last_normal_rect: Option<(i32, i32, i32, i32)>,
    zoom_scale: f32,
    gestures: GestureTracker,
}

#[inline]
fn to_color_f(c: Rgba) -> ColorF {
    ColorF::rgba(c.r, c.g, c.b, c.a)
}

unsafe fn read_lparam_wide(lparam: LPARAM) -> Option<String> {
    let ptr = lparam.0 as usize;
    if ptr <= 0x1000 {
        return None;
    }
    let wide_ptr = ptr as *const u16;
    let mut len = 0usize;
    while len < 128 && *wide_ptr.add(len) != 0 {
        len += 1;
    }
    let slice = std::slice::from_raw_parts(wide_ptr, len);
    Some(String::from_utf16_lossy(slice))
}

unsafe fn apply_theme_preset(hwnd: HWND, preset: ThemePreset, explicit_argb: Option<u32>) {
    let sys_mode = theme::win::read_system_theme_mode();
    let accent = match explicit_argb {
        Some(argb) => parse_colorization_argb(argb),
        None => theme::win::read_dwm_accent_color(),
    };
    let eff_mode = preset.effective_mode(sys_mode);
    let palette = ExplorerPalette::from_preset(preset, sys_mode, accent);
    theme::win::apply_native_menu_theme(eff_mode);
    apply_win11_dwm(hwnd, preset, sys_mode);
    {
        let mut guard = STATE.lock();
        if let Some(state) = guard.as_mut() {
            state.theme_preset = preset;
            state.theme_mode = eff_mode;
            state.palette = palette;
        }
    }
    let _ = InvalidateRect(hwnd, None, false);
}

unsafe fn sync_live_theme(hwnd: HWND, explicit_argb: Option<u32>) {
    let current_preset = {
        let guard = STATE.lock();
        guard.as_ref().map(|s| s.theme_preset).unwrap_or_default()
    };
    apply_theme_preset(hwnd, current_preset, explicit_argb);
}

impl ExplorerState {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd_raw as *mut _)
    }

    fn active_pane_idx(&self) -> usize {
        if self.panes.enabled {
            self.panes.active_pane.min(1)
        } else {
            0
        }
    }

    fn tab(&self) -> &TabState {
        self.panes.tab()
    }

    fn tab_mut(&mut self) -> &mut TabState {
        self.panes.tab_mut()
    }

    fn active_pane_layout(&self) -> &PaneLayoutInfo {
        &self.pane_layouts[self.active_pane_idx()]
    }

    fn active_tabs(&self) -> &[TabState] {
        &self.panes.active().tabs
    }

    fn active_tab_idx(&self) -> usize {
        self.panes.active().active_tab
    }
}

static STATE: Mutex<Option<ExplorerState>> = Mutex::new(None);
static WINLITE_THEME_MSG: AtomicU32 = AtomicU32::new(0);
static WINLITE_CONFIG_MSG: AtomicU32 = AtomicU32::new(0);

pub fn run_explorer(initial_dir: Option<String>, select_file: Option<String>) -> Result<(), String> {
    set_local_utc_offset_secs(local_utc_offset_secs());
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let msg_w = to_wide(WINLITE_THEME_BROADCAST_MSG);
        WINLITE_THEME_MSG.store(RegisterWindowMessageW(PCWSTR(msg_w.as_ptr())), Ordering::Relaxed);
        let cfg_msg_w = to_wide(WINLITE_CONFIG_BROADCAST_MSG);
        WINLITE_CONFIG_MSG.store(RegisterWindowMessageW(PCWSTR(cfg_msg_w.as_ptr())), Ordering::Relaxed);
    }
    let saved_raw_ws = load_window_state();
    let initial_preset = load_shared_theme_preset()
        .or_else(|| saved_raw_ws.as_ref().map(|ws| ws.theme))
        .unwrap_or_default();
    let sys_mode = theme::win::read_system_theme_mode();
    let sys_accent = theme::win::read_dwm_accent_color();
    let initial_theme_mode = initial_preset.effective_mode(sys_mode);
    let initial_palette = ExplorerPalette::from_preset(initial_preset, sys_mode, sys_accent);
    // Initialize native Win32 dark/light popup menu theming before creating windows or menus.
    theme::win::apply_native_menu_theme(initial_theme_mode);
    let ole_ok = init_ole();

    let hinst = unsafe { GetModuleHandleW(PCWSTR::null()).unwrap_or_default() };
    let class_w = to_wide(WINDOW_CLASS_NAME);
    let title_w = to_wide("File Explorer");

    let big_icon = load_embedded_icon(32);
    let small_icon = load_embedded_icon(16);

    unsafe {
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: big_icon,
            lpszClassName: PCWSTR(class_w.as_ptr()),
            ..zeroed()
        };
        if RegisterClassW(&wc) == 0 {
            return Err("RegisterClassW failed".to_string());
        }

        let saved_ws = saved_raw_ws.map(|ws| {
            let candidate = RECT {
                left: ws.left,
                top: ws.top,
                right: ws.left + ws.width,
                bottom: ws.top + ws.height,
            };
            let mon = MonitorFromRect(&candidate, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..zeroed()
            };
            if GetMonitorInfoW(mon, &mut mi).as_bool() {
                ws.clamp_to_work_area(
                    mi.rcWork.left,
                    mi.rcWork.top,
                    mi.rcWork.right,
                    mi.rcWork.bottom,
                )
            } else {
                ws
            }
        });

        let (win_x, win_y, win_w, win_h, start_max, initial_zoom, initial_normal) =
            if let Some(ws) = saved_ws {
                (
                    ws.left,
                    ws.top,
                    ws.width,
                    ws.height,
                    ws.maximized,
                    ws.zoom_scale,
                    Some((ws.left, ws.top, ws.width, ws.height)),
                )
            } else {
                (
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    DEFAULT_WIDTH,
                    DEFAULT_HEIGHT,
                    false,
                    1.0,
                    None,
                )
            };

        let hwnd = CreateWindowExW(
            Default::default(),
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            win_x,
            win_y,
            win_w,
            win_h,
            None,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("CreateWindowExW failed: {e}"))?;

        let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(big_icon.0 as isize));
        let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(small_icon.0 as isize));

        apply_win11_dwm(hwnd, initial_preset, sys_mode);
        let _ = register_drop_target(hwnd);

        D2D.with(|cell| {
            *cell.borrow_mut() = D2dRenderer::new(hwnd).ok();
        });
        WATCHER.with(|cell| {
            *cell.borrow_mut() = Some(DirWatcherManager::new(hwnd));
        });

        let no_session_arg = std::env::args().any(|a| a == "--no-session");
        let saved_session = session_file_path().and_then(|p| load_session_from_path(&p));
        let ephemeral_session = initial_dir.is_some() || select_file.is_some() || no_session_arg;

        let restore_session = saved_session
            .as_ref()
            .map(|s| s.restore_on_launch)
            .unwrap_or(true);
        let mut show_hidden = false;
        let mut panes = match (ephemeral_session, saved_session) {
            (false, Some(sess)) if sess.restore_on_launch => {
                show_hidden = sess.show_hidden;
                build_panes_from_session(&sess, show_hidden)
            }
            _ => build_default_panes(&initial_dir, &select_file, show_hidden),
        };

        for p in &mut panes.panes {
            for t in &mut p.tabs {
                load_tab_contents(t, show_hidden);
            }
        }
        if let Some(sel) = select_file.as_deref() {
            select_matching_path(panes.tab_mut(), sel);
        }

        let icons = Arc::new(AsyncIconStore::new(hwnd, WM_EXPLORER_ICON_READY));

        {
            let mut guard = STATE.lock();
            *guard = Some(ExplorerState {
                hwnd_raw: hwnd.0 as isize,
                panes,
                drives: enumerate_drives(),
                quick_dirs: load_quick_access().unwrap_or_else(quick_access_dirs),
                wsl_distros: enumerate_wsl_distros(),
                folder_views: HashMap::new(),
                show_hidden,
                restore_session,
                ephemeral_session,
                icons,
                undo_stack: UndoStack::default(),
                preview: PreviewOverlayState::default(),
                focus: TextFocus::None,
                edit_buf: String::new(),
                edit_cursor: 0,
                rename_target_path: None,
                sidebar_rename_idx: None,
                sidebar_ctx_target: None,
                sidebar_rect: RECT::default(),
                sidebar_scroll_y: 0,
                sidebar_content_h: 0,
                sidebar_quick_rects: Vec::new(),
                sidebar_drag_candidate: None,
                sidebar_dragging_idx: None,
                sidebar_drag_insert_idx: None,
                hitboxes: Vec::new(),
                hover_idx: None,
                dragging_scrollbar: None,
                dragging_splitter: false,
                split_ratio: 0.5,
                was_minimized: false,
                drag_candidate: None,
                drag_pending_collapse: None,
                marquee: None,
                drop_hover_hitbox: None,
                drop_hover_pane_bg: None,
                pane_layouts: [PaneLayoutInfo::default(), PaneLayoutInfo::default()],
                status_note: None,
                theme_preset: initial_preset,
                theme_mode: initial_theme_mode,
                palette: initial_palette,
                theme_picker_open: false,
                theme_picker_scroll: 0,
                last_rclick_pt: None,
                started_at: Instant::now(),
                window_ready: false,
                last_normal_rect: initial_normal,
                zoom_scale: initial_zoom,
                gestures: GestureTracker::default(),
            });
        }

        let _ = ShowWindow(hwnd, if start_max { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL });
        let _ = UpdateWindow(hwnd);

        let mut initial_rc = RECT::default();
        let got_rc = !start_max && GetWindowRect(hwnd, &mut initial_rc).is_ok();
        {
            let mut guard = STATE.lock();
            if let Some(state) = guard.as_mut() {
                if state.last_normal_rect.is_none() && got_rc {
                    let w = (initial_rc.right - initial_rc.left).max(1);
                    let h = (initial_rc.bottom - initial_rc.top).max(1);
                    state.last_normal_rect = Some((initial_rc.left, initial_rc.top, w, h));
                }
                state.window_ready = true;
            }
        }

        sync_watcher();
        let _ = InvalidateRect(hwnd, None, false);

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    WATCHER.with(|cell| {
        *cell.borrow_mut() = None;
    });
    D2D.with(|cell| {
        *cell.borrow_mut() = None;
    });
    {
        let mut guard = STATE.lock();
        *guard = None;
    }
    if ole_ok {
        uninit_ole();
    }
    Ok(())
}

fn build_default_panes(
    initial_dir: &Option<String>,
    select_file: &Option<String>,
    _show_hidden: bool,
) -> DualPaneState {
    let start_loc = match (select_file, initial_dir) {
        (Some(f), _) => {
            let p = Path::new(f);
            if let Some(parent) = p.parent() {
                Location::Dir(parent.to_string_lossy().to_string())
            } else {
                Location::ThisPc
            }
        }
        (None, Some(d)) => Location::Dir(d.clone()),
        (None, None) => Location::ThisPc,
    };
    DualPaneState::new(TabState::new(start_loc))
}

fn build_panes_from_session(sess: &SessionData, _show_hidden: bool) -> DualPaneState {
    let to_pane = |sp: &rust_explorer::model::SessionPane| -> PaneState {
        let mut tabs: Vec<TabState> = sp
            .tabs
            .iter()
            .map(|st| {
                let loc = if st.location.eq_ignore_ascii_case("This PC") || st.location.is_empty() {
                    Location::ThisPc
                } else {
                    Location::Dir(st.location.clone())
                };
                let mut t = TabState::new(loc);
                t.view_mode = st.view_mode;
                t.sort_field = st.sort_field;
                t.sort_order = st.sort_order;
                if let Some(gb) = st.group_by {
                    t.group_by = gb;
                }
                t
            })
            .collect();
        if tabs.is_empty() {
            tabs.push(TabState::new(Location::ThisPc));
        }
        let active_tab = sp.active_tab.min(tabs.len().saturating_sub(1));
        PaneState {
            tabs,
            active_tab,
            content_total_h: 0,
            content_view_h: 0,
        }
    };
    DualPaneState {
        enabled: sess.dual_pane,
        active_pane: if sess.dual_pane { sess.active_pane.min(1) } else { 0 },
        panes: [to_pane(&sess.panes[0]), to_pane(&sess.panes[1])],
    }
}

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut c_void,
    cb_data: usize,
}

unsafe fn apply_acrylic_composition_fallback(hwnd: HWND, gradient_abgr: u32) {
    let user32_w = to_wide("user32.dll");
    let Ok(hmod) = LoadLibraryW(PCWSTR(user32_w.as_ptr())) else {
        return;
    };
    let Some(proc) = GetProcAddress(hmod, PCSTR(b"SetWindowCompositionAttribute\0".as_ptr()))
    else {
        return;
    };
    type SetWcaFn = unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> BOOL;
    let set_wca: SetWcaFn = transmute(proc);
    let mut policy = AccentPolicy {
        accent_state: 4, // ACCENT_ENABLE_ACRYLICBLURBEHIND
        accent_flags: 2,
        gradient_color: gradient_abgr,
        animation_id: 0,
    };
    let mut data = WindowCompositionAttribData {
        attrib: 19, // WCA_ACCENT_POLICY
        pv_data: &mut policy as *mut AccentPolicy as *mut c_void,
        cb_data: size_of::<AccentPolicy>(),
    };
    let _ = set_wca(hwnd, &mut data);
}

unsafe fn apply_win11_dwm(hwnd: HWND, preset: ThemePreset, sys_mode: ThemeMode) {
    let cfg = dwm_window_config(preset, sys_mode);
    let margins = if cfg.backdrop == BackdropKind::None {
        MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 0,
            cyBottomHeight: 0,
        }
    } else {
        MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        }
    };
    let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

    let dark: i32 = cfg.colors.immersive_dark;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &dark as *const _ as *const _,
        size_of::<i32>() as u32,
    );
    let corner = DWMWCP_ROUND.0;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        &corner as *const _ as *const _,
        size_of::<i32>() as u32,
    );
    let border: u32 = cfg.colors.border_colorref;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_BORDER_COLOR,
        &border as *const _ as *const _,
        size_of::<u32>() as u32,
    );
    // DWMWA_CAPTION_COLOR = 35 (0xFFFFFFFF lets Acrylic/Mica show seamlessly behind caption controls)
    let caption: u32 = cfg.colors.caption_colorref;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWINDOWATTRIBUTE(35),
        &caption as *const _ as *const _,
        size_of::<u32>() as u32,
    );
    // DWMWA_SYSTEMBACKDROP_TYPE = 38 (disable legacy WCA blur so ClearGlass is pure 0-blur Sheet-of-Glass).
    win_lite_core::win_util::apply_window_composition_blur(hwnd, false);
    let backdrop_val: i32 = cfg.backdrop.dwm_system_backdrop_value();
    let res = DwmSetWindowAttribute(
        hwnd,
        DWMWINDOWATTRIBUTE(38),
        &backdrop_val as *const _ as *const _,
        size_of::<i32>() as u32,
    );
    win_lite_core::win_util::apply_clear_glass_alpha(hwnd, cfg.backdrop == BackdropKind::ClearGlass);
    if res.is_err() && cfg.backdrop == BackdropKind::Acrylic {
        apply_acrylic_composition_fallback(hwnd, cfg.acrylic_fallback_abgr);
    }
    let _ = SetWindowPos(
        hwnd,
        None,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
    );
}

fn load_tab_contents(tab: &mut TabState, show_hidden: bool) {
    tab.error_banner = None;
    match &tab.location {
        Location::ThisPc => {
            tab.entries.clear();
            tab.filtered_indices.clear();
            tab.display_rows.clear();
        }
        Location::Dir(path) => match read_dir_entries(path, show_hidden) {
            Ok(entries) => {
                tab.entries = entries;
                rebuild_filtered_indices(tab);
            }
            Err(err) => {
                tab.entries.clear();
                tab.filtered_indices.clear();
                tab.display_rows.clear();
                tab.error_banner = Some(err);
            }
        },
    }
}

fn select_matching_path(tab: &mut TabState, target_path: &str) -> bool {
    let target_lower = target_path.to_lowercase();
    for (row, &ei) in tab.filtered_indices.iter().enumerate() {
        if tab.entries[ei].path.to_lowercase() == target_lower {
            select_single(tab, row);
            return true;
        }
    }
    false
}

fn dpi_scale(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}

fn px(logical: i32, scale: f32) -> i32 {
    (logical as f32 * scale).round() as i32
}

fn pxf(logical: f32, scale: f32) -> f32 {
    (logical * scale).round()
}

fn ctrl_down() -> bool {
    unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 }
}

fn shift_down() -> bool {
    unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 }
}

fn alt_down() -> bool {
    unsafe { (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 }
}

fn char_to_byte(s: &str, cidx: usize) -> usize {
    s.char_indices()
        .nth(cidx)
        .map(|(i, _)| i)
        .unwrap_or(s.len())
}

fn sync_watcher() {
    let dirs = {
        let guard = STATE.lock();
        let Some(state) = guard.as_ref() else {
            return;
        };
        let mut out = Vec::new();
        if let Location::Dir(d) = &state.panes.panes[0].tab().location {
            out.push(d.clone());
        }
        if state.panes.enabled {
            if let Location::Dir(d) = &state.panes.panes[1].tab().location {
                out.push(d.clone());
            }
        }
        out
    };
    WATCHER.with(|cell| {
        if let Some(mgr) = cell.borrow_mut().as_mut() {
            mgr.set_watched_dirs(&dirs);
        }
    });
}

fn save_current_session() {
    let Some(path) = session_file_path() else {
        return;
    };
    let session = {
        let guard = STATE.lock();
        let Some(state) = guard.as_ref() else {
            return;
        };
        if state.ephemeral_session {
            return;
        }
        SessionData::from_dual_pane(&state.panes, state.show_hidden, state.restore_session)
    };
    let _ = save_session_to_path(&path, &session);
}

fn folder_sort_key(loc: &Location) -> String {
    loc.address_text()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

fn apply_folder_view(
    tab: &mut TabState,
    folder_views: &HashMap<String, (SortField, SortOrder, GroupBy)>,
) {
    let key = folder_sort_key(&tab.location);
    let (field, order, group_by) = folder_views
        .get(&key)
        .copied()
        .unwrap_or_else(|| default_view_for_location(&tab.location));
    tab.sort_field = field;
    tab.sort_order = order;
    tab.group_by = group_by;
    tab.collapsed_groups.clear();
}

fn navigate_active_tab(state: &mut ExplorerState, loc: Location) {
    let show_hidden = state.show_hidden;
    if loc == Location::ThisPc {
        state.drives = enumerate_drives();
        state.wsl_distros = enumerate_wsl_distros();
    } else if matches!(&loc, Location::Dir(p) if is_wsl_root(p)) {
        state.wsl_distros = enumerate_wsl_distros();
    }
    let pane_idx = state.active_pane_idx();
    let folder_views = &state.folder_views;
    let tab = state.panes.panes[pane_idx].tab_mut();
    navigate_history(tab, loc);
    apply_folder_view(tab, folder_views);
    load_tab_contents(tab, show_hidden);
    state.focus = TextFocus::None;
    state.status_note = None;
}

fn nav_back_active(state: &mut ExplorerState) -> bool {
    let pane_idx = state.active_pane_idx();
    let moved = {
        let folder_views = &state.folder_views;
        let tab = state.panes.panes[pane_idx].tab_mut();
        if go_back(tab) {
            apply_folder_view(tab, folder_views);
            true
        } else {
            false
        }
    };
    if moved {
        refresh_active_tab(state);
    }
    moved
}

fn nav_forward_active(state: &mut ExplorerState) -> bool {
    let pane_idx = state.active_pane_idx();
    let moved = {
        let folder_views = &state.folder_views;
        let tab = state.panes.panes[pane_idx].tab_mut();
        if go_forward(tab) {
            apply_folder_view(tab, folder_views);
            true
        } else {
            false
        }
    };
    if moved {
        refresh_active_tab(state);
    }
    moved
}

fn refresh_active_tab(state: &mut ExplorerState) {
    let show_hidden = state.show_hidden;
    if state.tab().location == Location::ThisPc {
        state.drives = enumerate_drives();
    }
    load_tab_contents(state.tab_mut(), show_hidden);
    state.status_note = None;
}

fn refresh_all_dir_tabs_outside_lock() {
    let (jobs, refresh_drives) = {
        let guard = STATE.lock();
        let Some(state) = guard.as_ref() else {
            return;
        };
        let show_hidden = state.show_hidden;
        let mut jobs = Vec::new();
        for (pi, pane) in state.panes.panes.iter().enumerate() {
            for (ti, tab) in pane.tabs.iter().enumerate() {
                if let Location::Dir(d) = &tab.location {
                    jobs.push((pi, ti, d.clone(), show_hidden));
                }
            }
        }
        let need_drives = state.panes.panes.iter().any(|p| p.tab().location == Location::ThisPc);
        (jobs, need_drives)
    };

    let drives = if refresh_drives {
        Some(enumerate_drives())
    } else {
        None
    };

    let mut results = Vec::with_capacity(jobs.len());
    for (pi, ti, dir, show_hidden) in jobs {
        let res = read_dir_entries(&dir, show_hidden);
        results.push((pi, ti, dir, res));
    }

    let mut guard = STATE.lock();
    let Some(state) = guard.as_mut() else {
        return;
    };
    if let Some(d) = drives {
        state.drives = d;
    }
    for (pi, ti, dir, res) in results {
        if let Some(tab) = state.panes.panes.get_mut(pi).and_then(|p| p.tabs.get_mut(ti)) {
            if tab.location == Location::Dir(dir) {
                let prev_selected: HashSet<String> = selected_entries(tab)
                    .into_iter()
                    .map(|e| e.path.to_ascii_lowercase())
                    .collect();
                tab.error_banner = None;
                match res {
                    Ok(entries) => {
                        tab.entries = entries;
                        tab.focused_idx = None;
                        tab.anchor_idx = None;
                        rebuild_filtered_indices(tab);
                        if !prev_selected.is_empty() {
                            tab.selected.clear();
                            for (row, &ei) in tab.filtered_indices.iter().enumerate() {
                                if prev_selected.contains(&tab.entries[ei].path.to_ascii_lowercase())
                                {
                                    tab.selected.insert(row);
                                    if tab.focused_idx.is_none() {
                                        tab.focused_idx = Some(row);
                                        tab.anchor_idx = Some(row);
                                    }
                                }
                            }
                        }
                    }
                    Err(err) => {
                        tab.entries.clear();
                        tab.filtered_indices.clear();
                        tab.display_rows.clear();
                        tab.error_banner = Some(err);
                    }
                }
            }
        }
    }
}

fn rect_contains(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

enum DropTarget {
    CopyMoveToDir(String),
    PinToQuickAccess,
}

fn compute_quick_insert_slot(rects: &[RECT], y: i32) -> usize {
    for (i, rc) in rects.iter().enumerate() {
        let mid = (rc.top + rc.bottom) / 2;
        if y < mid {
            return i;
        }
    }
    rects.len()
}

fn resolve_drop_target(
    state: &ExplorerState,
    cx: i32,
    cy: i32,
) -> (Option<DropTarget>, Option<usize>, Option<usize>) {
    if state.preview.open || state.theme_picker_open {
        return (None, None, None);
    }
    if let Some(idx) = hit_test(&state.hitboxes, cx, cy) {
        match &state.hitboxes[idx].action {
            HitAction::ListRow(pane, row) => {
                if let Some(tab) = state.panes.panes.get(*pane).map(|p| p.tab()) {
                    if let Some(&ei) = tab.filtered_indices.get(*row) {
                        if let Some(entry) = tab.entries.get(ei) {
                            if entry.is_dir {
                                return (
                                    Some(DropTarget::CopyMoveToDir(entry.path.clone())),
                                    Some(idx),
                                    None,
                                );
                            }
                        }
                    }
                }
            }
            HitAction::SidebarItem(path) | HitAction::SidebarQuickItem(_, path) => {
                if path != "__THIS_PC__"
                    && !is_wsl_root(path)
                    && Path::new(&maybe_extended_path(path)).is_dir()
                {
                    return (
                        Some(DropTarget::CopyMoveToDir(path.clone())),
                        Some(idx),
                        None,
                    );
                }
            }
            HitAction::SidebarQuickAccessDropZone => {
                return (Some(DropTarget::PinToQuickAccess), Some(idx), None);
            }
            HitAction::DriveCard(_, i) => {
                if let Some(d) = state.drives.get(*i) {
                    return (
                        Some(DropTarget::CopyMoveToDir(d.root.clone())),
                        Some(idx),
                        None,
                    );
                }
            }
            HitAction::QuickCard(_, i) => {
                if let Some((_, p)) = state.quick_dirs.get(*i) {
                    return (Some(DropTarget::CopyMoveToDir(p.clone())), Some(idx), None);
                }
            }
            HitAction::TabSelect(i) => {
                if let Some(t) = state.active_tabs().get(*i) {
                    if let Location::Dir(d) = &t.location {
                        if !is_wsl_root(d) {
                            return (Some(DropTarget::CopyMoveToDir(d.clone())), Some(idx), None);
                        }
                    }
                }
            }
            HitAction::TabClose(i) => {
                if let Some(t) = state.active_tabs().get(*i) {
                    if let Location::Dir(d) = &t.location {
                        if !is_wsl_root(d) {
                            return (
                                Some(DropTarget::CopyMoveToDir(d.clone())),
                                Some(idx.saturating_sub(1)),
                                None,
                            );
                        }
                    }
                }
            }
            HitAction::Breadcrumb(target) => {
                if target != "__THIS_PC__" && !is_wsl_root(target) {
                    return (
                        Some(DropTarget::CopyMoveToDir(target.clone())),
                        Some(idx),
                        None,
                    );
                }
            }
            _ => {}
        }
    }

    if rect_contains(&state.sidebar_rect, cx, cy) {
        return (None, None, None);
    }

    let pane_idx = if state.panes.enabled && rect_contains(&state.pane_layouts[1].bounds, cx, cy) {
        1
    } else {
        0
    };
    if let Location::Dir(d) = &state.panes.panes[pane_idx].tab().location {
        if !is_wsl_root(d) {
            return (
                Some(DropTarget::CopyMoveToDir(d.clone())),
                None,
                Some(pane_idx),
            );
        }
    }
    (None, None, None)
}

fn open_new_tab(state: &mut ExplorerState, loc: Location, select_path: Option<&str>) {
    let show_hidden = state.show_hidden;
    let mut tab = TabState::new(loc);
    apply_folder_view(&mut tab, &state.folder_views);
    load_tab_contents(&mut tab, show_hidden);
    if let Some(sel) = select_path {
        select_matching_path(&mut tab, sel);
    }
    let pane = state.panes.active_mut();
    pane.tabs.push(tab);
    pane.active_tab = pane.tabs.len() - 1;
    state.focus = TextFocus::None;
}

fn close_tab(state: &mut ExplorerState, idx: usize) -> bool {
    let active_pane = state.active_pane_idx();
    let pane = &mut state.panes.panes[active_pane];
    if pane.tabs.len() <= 1 {
        if state.panes.enabled {
            if active_pane == 0 {
                let right = state.panes.panes[1].clone();
                state.panes.panes[0] = right;
                state.panes.panes[1] = PaneState::new(TabState::new(Location::ThisPc));
            }
            state.panes.enabled = false;
            state.panes.active_pane = 0;
            state.focus = TextFocus::None;
            return false;
        }
        return true;
    }
    pane.tabs.remove(idx);
    if pane.active_tab >= pane.tabs.len() {
        pane.active_tab = pane.tabs.len() - 1;
    }
    state.focus = TextFocus::None;
    false
}

/// Navigates into folder OR returns a file path to launch asynchronously after releasing `STATE`.
fn activate_selected_row(state: &mut ExplorerState, row: usize) -> Option<String> {
    let entry_opt = state
        .tab()
        .filtered_indices
        .get(row)
        .and_then(|&ei| state.tab().entries.get(ei))
        .cloned();
    let entry = entry_opt?;
    if entry.is_dir {
        navigate_active_tab(state, Location::Dir(entry.path));
        None
    } else {
        Some(entry.path)
    }
}

fn start_inline_rename(state: &mut ExplorerState) {
    let target = {
        let sel = selected_entries(state.tab());
        sel.first().map(|e| (e.path.clone(), e.name.clone()))
    };
    if let Some((path, name)) = target {
        state.focus = TextFocus::InlineRename;
        state.rename_target_path = Some(path);
        state.edit_buf = name.clone();
        state.edit_cursor = name.chars().count();
    }
}

enum DeferredTextAction {
    None,
    OpenFile(String),
    ScopedQuickSearch(String),
    RenameItem(String, String),
}

fn commit_text_edit(state: &mut ExplorerState) -> DeferredTextAction {
    let focus = state.focus;
    let buf = state.edit_buf.trim().to_string();
    state.focus = TextFocus::None;

    match focus {
        TextFocus::AddressEdit => {
            if buf.eq_ignore_ascii_case("This PC") || buf.is_empty() {
                navigate_active_tab(state, Location::ThisPc);
            } else if is_wsl_root(&buf) || Path::new(&maybe_extended_path(&buf)).is_dir() {
                navigate_active_tab(state, Location::Dir(buf));
            } else if Path::new(&maybe_extended_path(&buf)).is_file() {
                return DeferredTextAction::OpenFile(buf);
            } else {
                state.status_note = Some(format!("Path not found: {buf}"));
            }
        }
        TextFocus::InlineRename => {
            if let Some(old_path) = state.rename_target_path.take() {
                if !buf.is_empty() {
                    return DeferredTextAction::RenameItem(old_path, buf);
                }
            }
        }
        TextFocus::SidebarRename => {
            if let Some(idx) = state.sidebar_rename_idx.take() {
                if !buf.is_empty() && rename_quick_access(&mut state.quick_dirs, idx, &buf) {
                    save_quick_access(&state.quick_dirs);
                    state.status_note = Some(format!("Renamed shortcut to \"{buf}\""));
                }
            }
        }
        TextFocus::FilterInput => {
            if let Some(row) = state.tab().focused_idx {
                if let Some(file_to_open) = activate_selected_row(state, row) {
                    return DeferredTextAction::OpenFile(file_to_open);
                }
            } else if let Location::Dir(dir) = &state.tab().location {
                return DeferredTextAction::ScopedQuickSearch(dir.clone());
            }
        }
        TextFocus::None => {}
    }
    DeferredTextAction::None
}

fn post_op_done(
    hwnd: HWND,
    status_note: String,
    select_path: Option<String>,
    enter_rename: bool,
    undo_records: Vec<UndoRecord>,
) {
    let payload = Box::new(OpDonePayload {
        status_note,
        select_path,
        enter_rename,
        undo_records,
    });
    let ptr = Box::into_raw(payload);
    unsafe {
        if PostMessageW(hwnd, WM_EXPLORER_OP_DONE, WPARAM(0), LPARAM(ptr as isize)).is_err() {
            drop(Box::from_raw(ptr));
        }
    }
}

fn spawn_new_folder(hwnd: HWND, dir: String) {
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let h = HWND(hwnd_raw as *mut _);
        match create_new_folder(h, &dir) {
            Ok(created) => {
                let undo = UndoRecord::new_folder(created.clone());
                post_op_done(h, "Created folder".to_string(), Some(created), true, vec![undo]);
            }
            Err(e) => post_op_done(h, e, None, false, Vec::new()),
        }
    });
}

fn spawn_rename_item(hwnd: HWND, old_path: String, new_name: String) {
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let h = HWND(hwnd_raw as *mut _);
        match rename_entry(h, &old_path, &new_name) {
            Ok(new_path) => {
                let mut undos = Vec::new();
                if new_path != old_path {
                    undos.push(UndoRecord::rename(old_path, new_path.clone()));
                }
                post_op_done(h, format!("Renamed to {new_name}"), Some(new_path), false, undos);
            }
            Err(e) => post_op_done(h, e, None, false, Vec::new()),
        }
    });
}

fn spawn_clipboard_paste(hwnd: HWND, dest: String, sources: Vec<String>, is_move: bool) {
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let h = HWND(hwnd_raw as *mut _);
        let (note, undos) = match paste_files(h, &dest, &sources, is_move) {
            Ok((n, undo)) => (
                format!("{} {n} item(s)", if is_move { "Moved" } else { "Pasted" }),
                undo.into_iter().collect(),
            ),
            Err(e) => (e, Vec::new()),
        };
        post_op_done(h, note, None, false, undos);
    });
}

fn spawn_delete_paths(hwnd: HWND, paths: Vec<String>, permanent: bool) {
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let h = HWND(hwnd_raw as *mut _);
        let count = paths.len();
        let (note, undos) = match delete_paths(h, &paths, permanent) {
            Ok(()) => {
                let undos = if permanent {
                    Vec::new()
                } else {
                    vec![UndoRecord::recycle_delete(paths)]
                };
                (
                    format!("{} {count} item(s)", if permanent { "Deleted" } else { "Recycled" }),
                    undos,
                )
            }
            Err(e) => (e, Vec::new()),
        };
        post_op_done(h, note, None, false, undos);
    });
}

fn spawn_drop_files(
    hwnd: HWND,
    dest: String,
    files: Vec<String>,
    ctrl_held: bool,
    shift_held: bool,
) {
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let h = HWND(hwnd_raw as *mut _);
        let dest_name = Path::new(&dest)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&dest)
            .to_string();
        let (note, undos) = match drop_files(h, &dest, &files, ctrl_held, shift_held) {
            Ok((moved, copied, undos)) => {
                let msg = if moved > 0 && copied > 0 {
                    format!("Moved {moved}, copied {copied} item(s) to {dest_name}")
                } else if moved > 0 {
                    format!("Moved {moved} item(s) to {dest_name}")
                } else if copied > 0 {
                    format!("Copied {copied} item(s) to {dest_name}")
                } else {
                    "No items dropped".to_string()
                };
                (msg, undos)
            }
            Err(e) => (e, Vec::new()),
        };
        post_op_done(h, note, None, false, undos);
    });
}

fn spawn_undo_action(hwnd: HWND, record: UndoRecord) {
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let h = HWND(hwnd_raw as *mut _);
        match execute_undo(h, &record) {
            Ok((note, sel)) => post_op_done(h, note, sel, false, Vec::new()),
            Err(e) => post_op_done(h, e, None, false, Vec::new()),
        }
    });
}

fn collect_selected_archives(state: &ExplorerState) -> Vec<String> {
    selected_entries(state.tab())
        .into_iter()
        .filter(|e| !e.is_dir && is_supported_archive(&e.path))
        .map(|e| e.path.clone())
        .collect()
}

fn extracting_status_message(archives: &[String]) -> String {
    if archives.len() == 1 {
        let name = Path::new(&archives[0])
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("archive");
        format!("Extracting {name}...")
    } else {
        format!("Extracting {} archives...", archives.len())
    }
}

fn spawn_extract_archives(hwnd: HWND, archives: Vec<String>, extract_here: bool) {
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let h = HWND(hwnd_raw as *mut _);
        let total = archives.len();
        let mut ok_count = 0usize;
        let mut last_dest: Option<String> = None;
        let mut first_err: Option<String> = None;
        let single_name = archives
            .first()
            .and_then(|p| Path::new(p).file_name().and_then(|s| s.to_str()))
            .unwrap_or("archive")
            .to_string();

        for path in &archives {
            match extract_archive(path, extract_here) {
                Ok(dest) => {
                    ok_count += 1;
                    last_dest = Some(dest);
                }
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }

        let (note, select_path) = if ok_count == 0 {
            (
                first_err.unwrap_or_else(|| "Extract failed".to_string()),
                None,
            )
        } else if total == 1 {
            if extract_here {
                (format!("Extracted {single_name} here"), None)
            } else {
                let folder_name = last_dest
                    .as_deref()
                    .and_then(|d| Path::new(d).file_name().and_then(|s| s.to_str()))
                    .unwrap_or("folder")
                    .to_string();
                (format!("Extracted to {folder_name}"), last_dest)
            }
        } else if let Some(err) = first_err {
            (
                format!("Extracted {ok_count}/{total}; {err}"),
                if extract_here { None } else { last_dest },
            )
        } else {
            (
                format!("Extracted {ok_count} archive(s)"),
                if extract_here { None } else { last_dest },
            )
        };

        post_op_done(h, note, select_path, false, Vec::new());
    });
}

fn spawn_compress_paths(
    hwnd: HWND,
    parent_dir: String,
    paths: Vec<String>,
    single_is_dir: bool,
    fmt: ArchiveFormat,
) {
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let h = HWND(hwnd_raw as *mut _);
        match compress_paths(&parent_dir, &paths, single_is_dir, fmt) {
            Ok(out_path) => {
                let name = Path::new(&out_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("archive")
                    .to_string();
                post_op_done(h, format!("Created {name}"), Some(out_path), false, Vec::new());
            }
            Err(e) => post_op_done(h, e, None, false, Vec::new()),
        }
    });
}

fn update_marquee_selection(state: &mut ExplorerState, pane: usize) {
    let Some(m) = state.marquee.clone() else {
        return;
    };
    let layout = state.pane_layouts[pane].clone();
    let lb = layout.list_bounds;
    let tab = state.panes.panes[pane].tab_mut();
    let hits = match layout.view_mode {
        ViewMode::Details => {
            marquee_select_details(&tab.display_rows, layout.row_h, m.anchor_content_y, m.curr_content_y)
        }
        ViewMode::ThumbnailGrid => marquee_select_grid(
            tab.filtered_indices.len(),
            layout.grid_cols,
            layout.grid_pad,
            layout.grid_tile_w,
            layout.grid_tile_h,
            layout.grid_gap,
            lb.left,
            (m.anchor_x, m.anchor_content_y, m.curr_x, m.curr_content_y),
        ),
    };
    let mut next = if m.additive {
        m.base_selected
    } else {
        HashSet::new()
    };
    next.extend(hits);
    if let Some(&last) = next.iter().max() {
        tab.focused_idx = Some(last);
        if tab.anchor_idx.is_none() {
            tab.anchor_idx = Some(last);
        }
    }
    tab.selected = next;
}

fn collect_selected_paths(state: &ExplorerState) -> Vec<String> {
    selected_entries(state.tab())
        .into_iter()
        .map(|e| e.path.clone())
        .collect()
}

fn row_height_px(scale: f32, zoom: f32) -> i32 {
    px((ROW_H * zoom).round() as i32, scale).max(16)
}

unsafe fn save_window_state_now(hwnd: HWND) {
    let (ready, cached_normal, zoom_scale, theme_preset) = {
        let guard = STATE.lock();
        let Some(state) = guard.as_ref() else {
            return;
        };
        (
            state.window_ready,
            state.last_normal_rect,
            state.zoom_scale,
            state.theme_preset,
        )
    };
    if !ready {
        return;
    }

    let zoomed = IsZoomed(hwnd).as_bool();
    let iconic = IsIconic(hwnd).as_bool();
    let mut wp = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..zeroed()
    };
    let has_wp = GetWindowPlacement(hwnd, &mut wp).is_ok();

    let normal_rect = if !zoomed && !iconic {
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_ok() {
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            if w > 0 && h > 0 {
                let rect = (rc.left, rc.top, w, h);
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    state.last_normal_rect = Some(rect);
                }
                Some(rect)
            } else {
                cached_normal
            }
        } else {
            cached_normal
        }
    } else {
        cached_normal.or_else(|| {
            if has_wp {
                let r = wp.rcNormalPosition;
                let w = r.right - r.left;
                let h = r.bottom - r.top;
                if w > 0 && h > 0 {
                    Some((r.left, r.top, w, h))
                } else {
                    None
                }
            } else {
                None
            }
        })
    };

    let Some((left, top, width, height)) = normal_rect else {
        return;
    };

    let maximized = zoomed || (iconic && has_wp && (wp.flags.0 & WPF_RESTORETOMAXIMIZED.0) != 0);
    save_window_state(&WindowState {
        left,
        top,
        width,
        height,
        maximized,
        zoom_scale: zoom_scale.clamp(MIN_ZOOM, MAX_ZOOM),
        theme: theme_preset,
    });
}

fn ensure_row_visible(state: &mut ExplorerState, row: usize) {
    let scale = dpi_scale(state.hwnd());
    let zoom = state.zoom_scale;
    let layout = state.active_pane_layout().clone();
    let view_h = layout.content_view_h;
    let tab = state.tab_mut();
    match tab.view_mode {
        ViewMode::Details => {
            let rh = row_height_px(scale, zoom);
            let vis_idx = tab
                .display_rows
                .iter()
                .position(|r| matches!(r, DisplayRow::Item { filtered_row } if *filtered_row == row))
                .unwrap_or(row);
            let y = (vis_idx as i32) * rh;
            if y < tab.scroll_y {
                tab.scroll_y = y;
            } else if y + rh > tab.scroll_y + view_h {
                tab.scroll_y = (y + rh - view_h).max(0);
            }
        }
        ViewMode::ThumbnailGrid => {
            let cols = layout.grid_cols.max(1);
            let grid_row = row / cols;
            let tile_zoom = zoom.clamp(0.8, 1.5);
            let tile_h = px((THUMB_TILE_H * tile_zoom).round() as i32, scale);
            let gap = px(THUMB_GAP as i32, scale);
            let pad = px(10, scale);
            let step = tile_h + gap;
            let y = pad + (grid_row as i32) * step;
            if y < tab.scroll_y {
                tab.scroll_y = y;
            } else if y + tile_h > tab.scroll_y + view_h {
                tab.scroll_y = (y + tile_h - view_h).max(0);
            }
        }
    }
}

fn queue_preview_for_selection(state: &mut ExplorerState) -> Option<(u64, FileEntry)> {
    let entry = selected_entries(state.tab())
        .first()
        .cloned()
        .cloned()
        .or_else(|| {
            state
                .tab()
                .focused_idx
                .and_then(|r| state.tab().filtered_indices.get(r))
                .and_then(|&ei| state.tab().entries.get(ei))
                .cloned()
        })?;
    state.theme_picker_open = false;
    state.preview.open = true;
    state.preview.request_id = state.preview.request_id.wrapping_add(1);
    state.preview.data = None;
    state.preview.scroll_y = 0;
    Some((state.preview.request_id, entry))
}

fn toggle_dual_pane_in_state(state: &mut ExplorerState) {
    let show_hidden = state.show_hidden;
    let enabled = state.panes.toggle();
    if enabled {
        let right = &mut state.panes.panes[1];
        if right.tab().entries.is_empty() && right.tab().location != Location::ThisPc {
            load_tab_contents(right.tab_mut(), show_hidden);
        }
        if right.tab().location == Location::ThisPc {
            state.drives = enumerate_drives();
        }
    }
    state.status_note = Some(if enabled {
        "Split view: On (Tab to switch pane)".to_string()
    } else {
        "Split view: Off".to_string()
    });
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let size_type = wparam.0 as u32;
            if size_type == SIZE_MINIMIZED {
                // Idle memory diet: evict cached ID2D1Bitmaps + thumbnails + watchers before trimming WS.
                D2D.with(|cell| {
                    if let Some(r) = cell.borrow_mut().as_mut() {
                        r.release_target();
                    }
                });
                WATCHER.with(|cell| {
                    if let Some(mgr) = cell.borrow_mut().as_mut() {
                        mgr.stop_all();
                    }
                });
                let icons = {
                    let mut guard = STATE.lock();
                    guard.as_mut().map(|s| {
                        s.was_minimized = true;
                        if !s.preview.open {
                            s.preview.data = None;
                        }
                        Arc::clone(&s.icons)
                    })
                };
                if let Some(ic) = icons {
                    ic.evict_thumbnails();
                }
                trim_working_set();
            } else {
                let w = (lparam.0 & 0xFFFF) as u32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
                if w > 0 && h > 0 {
                    D2D.with(|cell| {
                        if let Some(r) = cell.borrow_mut().as_mut() {
                            let _ = r.resize(w, h);
                        }
                    });
                }
                if size_type == SIZE_MAXIMIZED || size_type == SIZE_RESTORED {
                    save_window_state_now(hwnd);
                    let resume = {
                        let mut guard = STATE.lock();
                        guard.as_mut().is_some_and(|s| {
                            if s.was_minimized {
                                s.was_minimized = false;
                                true
                            } else {
                                false
                            }
                        })
                    };
                    if resume {
                        sync_watcher();
                        refresh_all_dir_tabs_outside_lock();
                    }
                }
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            save_window_state_now(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            save_window_state_now(hwnd);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DPICHANGED => {
            let suggested = &*(lparam.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            let section = read_lparam_wide(lparam);
            if is_theme_setting_change(section.as_deref()) {
                sync_live_theme(hwnd, None);
            }
            LRESULT(0)
        }
        WM_DWMCOLORIZATIONCOLORCHANGED => {
            sync_live_theme(hwnd, Some(wparam.0 as u32));
            LRESULT(0)
        }
        WM_THEMECHANGED => {
            sync_live_theme(hwnd, None);
            LRESULT(0)
        }
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => {
            if let Some(lres) = shell_menu::handle_menu_msg(msg, wparam, lparam) {
                lres
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as isize == HTCLIENT {
                let use_split_cursor = {
                    let guard = STATE.lock();
                    guard.as_ref().is_some_and(|s| {
                        s.dragging_splitter
                            || s.hover_idx
                                .and_then(|i| s.hitboxes.get(i))
                                .is_some_and(|hb| matches!(hb.action, HitAction::PaneSplitter))
                    })
                };
                if use_split_cursor {
                    if let Ok(cur) = LoadCursorW(None, IDC_SIZEWE) {
                        let _ = SetCursor(cur);
                        return LRESULT(1);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_EXPLORER_ICON_READY => {
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_EXPLORER_PREVIEW_READY => {
            let ptr = lparam.0 as *mut PreviewData;
            if !ptr.is_null() {
                let data = *Box::from_raw(ptr);
                let mut repaint = false;
                {
                    let mut guard = STATE.lock();
                    if let Some(state) = guard.as_mut() {
                        if state.preview.open && state.preview.request_id == data.request_id {
                            state.preview.data = Some(data);
                            repaint = true;
                        }
                    }
                }
                if repaint {
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_EXPLORER_DIR_CHANGED => {
            let ptr = lparam.0 as *mut DirChangeEvent;
            if !ptr.is_null() {
                let ev = Box::from_raw(ptr);
                let jobs = {
                    let guard = STATE.lock();
                    if let Some(state) = guard.as_ref() {
                        let active_pane = state.active_pane_idx();
                        let mut out = Vec::new();
                        for (pi, pane) in state.panes.panes.iter().enumerate() {
                            if pi == 1 && !state.panes.enabled {
                                continue;
                            }
                            let ti = pane.active_tab;
                            if pi == active_pane && state.focus == TextFocus::InlineRename {
                                continue;
                            }
                            if let Some(tab) = pane.tabs.get(ti) {
                                if let Location::Dir(d) = &tab.location {
                                    if d.eq_ignore_ascii_case(&ev.dir) {
                                        out.push((pi, ti, d.clone(), state.show_hidden));
                                    }
                                }
                            }
                        }
                        out
                    } else {
                        Vec::new()
                    }
                };
                if !jobs.is_empty() {
                    let mut results = Vec::with_capacity(jobs.len());
                    for (pi, ti, d, show_hidden) in jobs {
                        results.push((pi, ti, d.clone(), read_dir_entries(&d, show_hidden)));
                    }
                    {
                        let mut guard = STATE.lock();
                        if let Some(state) = guard.as_mut() {
                            let active_pane = state.active_pane_idx();
                            let active_tab = state.panes.panes[active_pane].active_tab;
                            let renaming = state.focus == TextFocus::InlineRename;
                            for (pi, ti, dir, res) in results {
                                if renaming && pi == active_pane && ti == active_tab {
                                    continue;
                                }
                                if let Some(tab) =
                                    state.panes.panes.get_mut(pi).and_then(|p| p.tabs.get_mut(ti))
                                {
                                    if tab.location == Location::Dir(dir) {
                                        let prev_sel: HashSet<String> = selected_entries(tab)
                                            .into_iter()
                                            .map(|e| e.path.to_ascii_lowercase())
                                            .collect();
                                        tab.error_banner = None;
                                        match res {
                                            Ok(entries) => {
                                                tab.entries = entries;
                                                tab.focused_idx = None;
                                                tab.anchor_idx = None;
                                                rebuild_filtered_indices(tab);
                                                if !prev_sel.is_empty() {
                                                    tab.selected.clear();
                                                    for (row, &ei) in
                                                        tab.filtered_indices.iter().enumerate()
                                                    {
                                                        if prev_sel.contains(
                                                            &tab.entries[ei]
                                                                .path
                                                                .to_ascii_lowercase(),
                                                        ) {
                                                            tab.selected.insert(row);
                                                            if tab.focused_idx.is_none() {
                                                                tab.focused_idx = Some(row);
                                                                tab.anchor_idx = Some(row);
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            Err(err) => {
                                                tab.entries.clear();
                                                tab.filtered_indices.clear();
                                                tab.display_rows.clear();
                                                tab.error_banner = Some(err);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_EXPLORER_OP_DONE => {
            let ptr = lparam.0 as *mut OpDonePayload;
            if !ptr.is_null() {
                let payload = Box::from_raw(ptr);
                refresh_all_dir_tabs_outside_lock();
                {
                    let mut guard = STATE.lock();
                    if let Some(state) = guard.as_mut() {
                        for rec in payload.undo_records {
                            state.undo_stack.push(rec);
                        }
                        let mut matched = false;
                        if let Some(sel) = payload.select_path.as_deref() {
                            matched = select_matching_path(state.tab_mut(), sel);
                        }
                        if matched {
                            if let Some(r) = state.tab().focused_idx {
                                ensure_row_visible(state, r);
                            }
                        }
                        if payload.enter_rename && matched {
                            start_inline_rename(state);
                        }
                        state.status_note = Some(payload.status_note);
                    }
                }
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_COPYDATA => {
            let cds = &*(lparam.0 as *const COPYDATASTRUCT);
            if !cds.lpData.is_null() && cds.cbData > 0 {
                let slice = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                let target = String::from_utf8_lossy(slice)
                    .trim_end_matches('\0')
                    .to_string();
                let handled = {
                    let mut guard = STATE.lock();
                    if let Some(state) = guard.as_mut() {
                        if cds.dwData == COPYDATA_SELECT_PATH {
                            let p = Path::new(&target);
                            let loc = p
                                .parent()
                                .map(|par| Location::Dir(par.to_string_lossy().to_string()))
                                .unwrap_or(Location::ThisPc);
                            open_new_tab(state, loc, Some(&target));
                        } else if cds.dwData == COPYDATA_OPEN_PATH {
                            let loc = if target.is_empty() || target.eq_ignore_ascii_case("This PC") {
                                Location::ThisPc
                            } else {
                                Location::Dir(target)
                            };
                            open_new_tab(state, loc, None);
                        }
                        true
                    } else {
                        false
                    }
                };
                if handled {
                    sync_watcher();
                    if IsIconic(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    } else {
                        let _ = ShowWindow(hwnd, SW_SHOW);
                    }
                    let _ = SetForegroundWindow(hwnd);
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(1)
        }
        WM_CHAR => {
            let code = wparam.0 as u32;
            let mut repaint = false;
            {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    if state.preview.open || state.theme_picker_open {
                        return LRESULT(0);
                    }
                    if state.focus == TextFocus::None {
                        if code > 0x20 && !ctrl_down() && !alt_down() {
                            if let Some(ch) = char::from_u32(code) {
                                if !ch.is_control() && matches!(state.tab().location, Location::Dir(_)) {
                                    state.focus = TextFocus::FilterInput;
                                    state.edit_buf = state.tab().filter_text.clone();
                                    state.edit_buf.push(ch);
                                    state.edit_cursor = state.edit_buf.chars().count();
                                    let new_filter = state.edit_buf.clone();
                                    let tab = state.tab_mut();
                                    tab.filter_text = new_filter;
                                    tab.scroll_y = 0;
                                    rebuild_filtered_indices(tab);
                                    repaint = true;
                                }
                            }
                        }
                    } else {
                        if code == 0x08 {
                            if state.edit_cursor > 0 {
                                let end = char_to_byte(&state.edit_buf, state.edit_cursor);
                                let start = char_to_byte(&state.edit_buf, state.edit_cursor - 1);
                                state.edit_buf.replace_range(start..end, "");
                                state.edit_cursor -= 1;
                                repaint = true;
                            }
                        } else if code >= 0x20 {
                            if let Some(ch) = char::from_u32(code) {
                                if !ch.is_control() {
                                    let idx = char_to_byte(&state.edit_buf, state.edit_cursor);
                                    state.edit_buf.insert(idx, ch);
                                    state.edit_cursor += 1;
                                    repaint = true;
                                }
                            }
                        }
                        if state.focus == TextFocus::FilterInput {
                            let f = state.edit_buf.clone();
                            let tab = state.tab_mut();
                            tab.filter_text = f;
                            tab.scroll_y = 0;
                            rebuild_filtered_indices(tab);
                        }
                    }
                }
            }
            if repaint {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam.0 as u16;
            let is_ctrl = ctrl_down();
            let is_shift = shift_down();
            let is_alt = alt_down();
            let mut destroy_win = false;
            let mut need_watcher_sync = false;
            let mut zoom_changed = false;
            let mut deferred_file: Option<String> = None;
            let mut deferred_qs: Option<Option<String>> = None;
            let mut deferred_rename: Option<(String, String)> = None;
            let mut deferred_new_folder: Option<String> = None;
            let mut deferred_undo: Option<UndoRecord> = None;
            let mut deferred_preview: Option<(u64, FileEntry)> = None;
            let mut clip_copy: Option<(Vec<String>, bool)> = None;
            let mut do_paste_dest: Option<String> = None;
            let mut do_del: Option<(Vec<String>, bool)> = None;

            {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    if state.focus != TextFocus::None {
                        match vk {
                            x if x == VK_ESCAPE.0 => {
                                if state.focus == TextFocus::FilterInput {
                                    state.tab_mut().filter_text.clear();
                                    rebuild_filtered_indices(state.tab_mut());
                                }
                                state.focus = TextFocus::None;
                                state.rename_target_path = None;
                                state.sidebar_rename_idx = None;
                            }
                            x if x == VK_RETURN.0 => {
                                let prev_loc = state.tab().location.clone();
                                match commit_text_edit(state) {
                                    DeferredTextAction::OpenFile(f) => deferred_file = Some(f),
                                    DeferredTextAction::ScopedQuickSearch(d) => {
                                        let opt = if is_wsl_root(&d) { None } else { Some(d) };
                                        deferred_qs = Some(opt);
                                    }
                                    DeferredTextAction::RenameItem(old, new) => {
                                        deferred_rename = Some((old, new));
                                    }
                                    DeferredTextAction::None => {}
                                }
                                if state.tab().location != prev_loc {
                                    need_watcher_sync = true;
                                }
                            }
                            x if x == VK_LEFT.0 && state.edit_cursor > 0 => state.edit_cursor -= 1,
                            x if x == VK_RIGHT.0 && state.edit_cursor < state.edit_buf.chars().count() => {
                                state.edit_cursor += 1
                            }
                            x if x == VK_HOME.0 => state.edit_cursor = 0,
                            x if x == VK_END.0 => state.edit_cursor = state.edit_buf.chars().count(),
                            x if x == VK_DELETE.0 => {
                                let total = state.edit_buf.chars().count();
                                if state.edit_cursor < total {
                                    let start = char_to_byte(&state.edit_buf, state.edit_cursor);
                                    let end = char_to_byte(&state.edit_buf, state.edit_cursor + 1);
                                    state.edit_buf.replace_range(start..end, "");
                                    if state.focus == TextFocus::FilterInput {
                                        let f = state.edit_buf.clone();
                                        state.tab_mut().filter_text = f;
                                        rebuild_filtered_indices(state.tab_mut());
                                    }
                                }
                            }
                            x if is_ctrl && x == b'A' as u16 => {
                                state.edit_buf.clear();
                                state.edit_cursor = 0;
                                if state.focus == TextFocus::FilterInput {
                                    state.tab_mut().filter_text.clear();
                                    rebuild_filtered_indices(state.tab_mut());
                                }
                            }
                            _ => {}
                        }
                    } else if state.preview.open {
                        match vk {
                            x if x == VK_ESCAPE.0 || x == VK_SPACE.0 => {
                                state.preview.open = false;
                                state.preview.data = None;
                            }
                            x if x == VK_NEXT.0 => {
                                state.preview.scroll_y = state.preview.scroll_y.saturating_add(160);
                            }
                            x if x == VK_PRIOR.0 => {
                                state.preview.scroll_y = (state.preview.scroll_y - 160).max(0);
                            }
                            x if x == VK_DOWN.0
                                || x == VK_UP.0
                                || x == VK_LEFT.0
                                || x == VK_RIGHT.0 =>
                            {
                                let len = state.tab().filtered_indices.len();
                                if len > 0 {
                                    let cur = state.tab().focused_idx.unwrap_or(0);
                                    let next = if x == VK_DOWN.0 || x == VK_RIGHT.0 {
                                        (cur + 1).min(len - 1)
                                    } else {
                                        cur.saturating_sub(1)
                                    };
                                    if next != cur {
                                        select_single(state.tab_mut(), next);
                                        ensure_row_visible(state, next);
                                        deferred_preview = queue_preview_for_selection(state);
                                    }
                                }
                            }
                            _ => {}
                        }
                    } else if state.theme_picker_open {
                        match vk {
                            x if x == VK_ESCAPE.0 => {
                                state.theme_picker_open = false;
                            }
                            x if x == VK_NEXT.0 => {
                                state.theme_picker_scroll =
                                    state.theme_picker_scroll.saturating_add(160);
                            }
                            x if x == VK_PRIOR.0 => {
                                state.theme_picker_scroll =
                                    (state.theme_picker_scroll - 160).max(0);
                            }
                            x if x == VK_DOWN.0 => {
                                state.theme_picker_scroll =
                                    state.theme_picker_scroll.saturating_add(64);
                            }
                            x if x == VK_UP.0 => {
                                state.theme_picker_scroll =
                                    (state.theme_picker_scroll - 64).max(0);
                            }
                            _ => {}
                        }
                    } else {
                        match vk {
                            x if is_alt && x == VK_LEFT.0 => {
                                if nav_back_active(state) {
                                    need_watcher_sync = true;
                                }
                            }
                            x if is_alt && x == VK_RIGHT.0 => {
                                if nav_forward_active(state) {
                                    need_watcher_sync = true;
                                }
                            }
                            x if (is_alt && x == VK_UP.0) || x == VK_BACK.0 => {
                                if let Some(parent) = parent_location(&state.tab().location) {
                                    navigate_active_tab(state, parent);
                                    need_watcher_sync = true;
                                }
                            }
                            x if x == VK_F5.0 || x == VK_BROWSER_REFRESH => {
                                refresh_active_tab(state);
                            }
                            x if x == VK_BROWSER_BACK => {
                                if nav_back_active(state) {
                                    need_watcher_sync = true;
                                }
                            }
                            x if x == VK_BROWSER_FORWARD => {
                                if nav_forward_active(state) {
                                    need_watcher_sync = true;
                                }
                            }
                            x if is_ctrl && (x == VK_OEM_PLUS || x == VK_ADD) => {
                                let next = step_zoom(state.zoom_scale, 0.10);
                                if (next - state.zoom_scale).abs() > 0.001 {
                                    state.zoom_scale = next;
                                    zoom_changed = true;
                                }
                                state.status_note = Some(format!(
                                    "Zoom: {}%",
                                    (state.zoom_scale * 100.0).round() as i32
                                ));
                            }
                            x if is_ctrl && (x == VK_OEM_MINUS || x == VK_SUBTRACT) => {
                                let next = step_zoom(state.zoom_scale, -0.10);
                                if (next - state.zoom_scale).abs() > 0.001 {
                                    state.zoom_scale = next;
                                    zoom_changed = true;
                                }
                                state.status_note = Some(format!(
                                    "Zoom: {}%",
                                    (state.zoom_scale * 100.0).round() as i32
                                ));
                            }
                            x if is_ctrl && x == b'0' as u16 => {
                                if (state.zoom_scale - 1.0).abs() > 0.001 {
                                    state.zoom_scale = 1.0;
                                    zoom_changed = true;
                                }
                                state.status_note = Some("Zoom: 100%".to_string());
                            }
                            x if x == VK_F3.0 || (is_ctrl && is_shift && x == b'E' as u16) => {
                                toggle_dual_pane_in_state(state);
                                need_watcher_sync = true;
                            }
                            x if is_ctrl && is_shift && x == b'V' as u16 => {
                                let tab = state.tab_mut();
                                tab.view_mode = tab.view_mode.toggled();
                                tab.scroll_y = 0;
                                rebuild_filtered_indices(tab);
                                state.status_note = Some(match tab.view_mode {
                                    ViewMode::Details => "View: Details".to_string(),
                                    ViewMode::ThumbnailGrid => "View: Thumbnail Grid".to_string(),
                                });
                            }
                            x if is_ctrl && is_shift && x == b'S' as u16 => {
                                state.restore_session = !state.restore_session;
                                state.status_note = Some(if state.restore_session {
                                    "Session restore: On".to_string()
                                } else {
                                    "Session restore: Off".to_string()
                                });
                            }
                            x if x == VK_SPACE.0 && !is_ctrl && !is_alt => {
                                deferred_preview = queue_preview_for_selection(state);
                            }
                            x if is_ctrl && x == b'Z' as u16 => {
                                if let Some(rec) = state.undo_stack.pop() {
                                    state.status_note = Some(format!("Undoing: {}", rec.label));
                                    deferred_undo = Some(rec);
                                } else {
                                    state.status_note = Some("Nothing to undo".to_string());
                                }
                            }
                            x if is_ctrl && x == b'T' as u16 => {
                                let loc = state.tab().location.clone();
                                open_new_tab(state, loc, None);
                                need_watcher_sync = true;
                            }
                            x if is_ctrl && x == b'W' as u16 => {
                                let idx = state.active_tab_idx();
                                destroy_win = close_tab(state, idx);
                                need_watcher_sync = true;
                            }
                            x if is_ctrl && x == VK_TAB.0 => {
                                let pane = state.panes.active_mut();
                                if pane.tabs.len() > 1 {
                                    pane.active_tab = (pane.active_tab + 1) % pane.tabs.len();
                                    need_watcher_sync = true;
                                }
                            }
                            x if !is_ctrl && !is_alt && x == VK_TAB.0 && state.panes.enabled => {
                                state.panes.switch_active_pane();
                            }
                            x if (is_ctrl && x == b'L' as u16) || (is_alt && x == b'D' as u16) => {
                                state.focus = TextFocus::AddressEdit;
                                state.edit_buf = state.tab().location.address_text();
                                state.edit_cursor = state.edit_buf.chars().count();
                            }
                            x if is_ctrl && x == b'F' as u16 => {
                                state.focus = TextFocus::FilterInput;
                                state.edit_buf = state.tab().filter_text.clone();
                                state.edit_cursor = state.edit_buf.chars().count();
                            }
                            x if is_ctrl && x == b'A' as u16 => {
                                let len = state.tab().filtered_indices.len();
                                let tab = state.tab_mut();
                                tab.selected = (0..len).collect();
                            }
                            x if is_ctrl && x == b'C' as u16 => {
                                let p = collect_selected_paths(state);
                                if !p.is_empty() {
                                    clip_copy = Some((p, false));
                                }
                            }
                            x if is_ctrl && x == b'X' as u16 => {
                                let p = collect_selected_paths(state);
                                if !p.is_empty() {
                                    clip_copy = Some((p, true));
                                }
                            }
                            x if is_ctrl && x == b'V' as u16 => {
                                if let Location::Dir(dest) = state.tab().location.clone() {
                                    do_paste_dest = Some(dest);
                                }
                            }
                            x if is_ctrl && is_shift && x == b'N' as u16 => {
                                if let Location::Dir(dir) = state.tab().location.clone() {
                                    deferred_new_folder = Some(dir);
                                }
                            }
                            x if x == VK_F2.0 => start_inline_rename(state),
                            x if x == VK_DELETE.0 => {
                                let p = collect_selected_paths(state);
                                if !p.is_empty() {
                                    do_del = Some((p, is_shift));
                                }
                            }
                            x if x == VK_RETURN.0 => {
                                if let Some(row) = state.tab().focused_idx {
                                    deferred_file = activate_selected_row(state, row);
                                    if deferred_file.is_none() {
                                        need_watcher_sync = true;
                                    }
                                }
                            }
                            x if x == VK_DOWN.0
                                || x == VK_UP.0
                                || x == VK_LEFT.0
                                || x == VK_RIGHT.0
                                || x == VK_PRIOR.0
                                || x == VK_NEXT.0
                                || x == VK_HOME.0
                                || x == VK_END.0 =>
                            {
                                let len = state.tab().filtered_indices.len();
                                if len > 0 {
                                    let view_mode = state.tab().view_mode;
                                    let layout = state.active_pane_layout().clone();
                                    let cols = layout.grid_cols.max(1);
                                    let cur = state.tab().focused_idx.unwrap_or(0);
                                    let scale = dpi_scale(hwnd);
                                    let page = match view_mode {
                                        ViewMode::Details => {
                                            let rh = row_height_px(scale, state.zoom_scale).max(1);
                                            (layout.content_view_h / rh).max(1) as usize
                                        }
                                        ViewMode::ThumbnailGrid => {
                                            let tile_zoom = state.zoom_scale.clamp(0.8, 1.5);
                                            let tile_h = px((THUMB_TILE_H * tile_zoom).round() as i32, scale);
                                            let gap = px(THUMB_GAP as i32, scale);
                                            let rows = (layout.content_view_h / (tile_h + gap).max(1)).max(1) as usize;
                                            rows * cols
                                        }
                                    };
                                    let next = match (view_mode, vk) {
                                        (ViewMode::ThumbnailGrid, k) if k == VK_RIGHT.0 => {
                                            (cur + 1).min(len - 1)
                                        }
                                        (ViewMode::ThumbnailGrid, k) if k == VK_LEFT.0 => {
                                            cur.saturating_sub(1)
                                        }
                                        (ViewMode::ThumbnailGrid, k) if k == VK_DOWN.0 => {
                                            (cur + cols).min(len - 1)
                                        }
                                        (ViewMode::ThumbnailGrid, k) if k == VK_UP.0 => {
                                            cur.saturating_sub(cols)
                                        }
                                        (_, k) if k == VK_DOWN.0 => (cur + 1).min(len - 1),
                                        (_, k) if k == VK_UP.0 => cur.saturating_sub(1),
                                        (_, k) if k == VK_NEXT.0 => (cur + page).min(len - 1),
                                        (_, k) if k == VK_PRIOR.0 => cur.saturating_sub(page),
                                        (_, k) if k == VK_HOME.0 => 0,
                                        (_, k) if k == VK_END.0 => len - 1,
                                        _ => cur,
                                    };
                                    if is_shift {
                                        select_range(state.tab_mut(), next);
                                    } else {
                                        select_single(state.tab_mut(), next);
                                    }
                                    ensure_row_visible(state, next);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }

            if zoom_changed {
                save_window_state_now(hwnd);
            }
            if need_watcher_sync {
                sync_watcher();
            }
            if let Some((old, new)) = deferred_rename {
                spawn_rename_item(hwnd, old, new);
            }
            if let Some(dir) = deferred_new_folder {
                spawn_new_folder(hwnd, dir);
            }
            if let Some(rec) = deferred_undo {
                spawn_undo_action(hwnd, rec);
            }
            if let Some((req_id, entry)) = deferred_preview {
                spawn_preview_load(hwnd, req_id, entry);
            }
            if let Some((paths, is_cut)) = clip_copy {
                let res = clipboard_set_files(hwnd, &paths, is_cut);
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    state.status_note = Some(match res {
                        Ok(()) => format!(
                            "{} {} item(s) to clipboard",
                            if is_cut { "Cut" } else { "Copied" },
                            paths.len()
                        ),
                        Err(e) => e,
                    });
                }
            }
            if let Some(dest) = do_paste_dest {
                if let Some((sources, is_move)) = clipboard_get_files(hwnd) {
                    spawn_clipboard_paste(hwnd, dest, sources, is_move);
                } else {
                    let mut guard = STATE.lock();
                    if let Some(state) = guard.as_mut() {
                        state.status_note = Some("Clipboard has no files".to_string());
                    }
                }
            }
            if let Some((paths, perm)) = do_del {
                spawn_delete_paths(hwnd, paths, perm);
            }
            if let Some(file) = deferred_file {
                shell_open_async(file, None);
            }
            if let Some(opt_dir) = deferred_qs {
                open_quicksearch_scoped_async(hwnd, opt_dir);
            }
            if destroy_win {
                let _ = DestroyWindow(hwnd);
            } else {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            TRACKING_LEAVE.with(|t| {
                if !*t.borrow() {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if TrackMouseEvent(&mut tme).is_ok() {
                        *t.borrow_mut() = true;
                    }
                }
            });

            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let lbtn_down = (wparam.0 & (MK_LBUTTON.0 as usize)) != 0;
            let mut drag_paths: Option<Vec<String>> = None;
            let mut need_set_cap = false;
            let mut need_paint = false;

            {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    if state.dragging_splitter {
                        let mut client = RECT::default();
                        let _ = GetClientRect(hwnd, &mut client);
                        let width = (client.right - client.left).max(1) as f32;
                        let scale = dpi_scale(hwnd);
                        let sidebar_w = pxf(SIDEBAR_W, scale).min(width / 3.0);
                        let main_left = sidebar_w + pxf(4.0, scale);
                        let main_w = (width - main_left - pxf(8.0, scale)).max(40.0);
                        state.split_ratio = ((x as f32 - main_left) / main_w).clamp(0.2, 0.8);
                        need_paint = true;
                    } else if let Some(pane_idx) = state.dragging_scrollbar {
                        let layout = state.pane_layouts[pane_idx].clone();
                        let tr = layout.scroll_track_rect;
                        let track_h = (tr.bottom - tr.top).max(1);
                        let ratio = ((y - tr.top) as f32 / track_h as f32).clamp(0.0, 1.0);
                        let max_scroll = (layout.content_total_h - layout.content_view_h).max(0);
                        state.panes.panes[pane_idx].tab_mut().scroll_y =
                            (ratio * max_scroll as f32).round() as i32;
                        need_paint = true;
                    } else if state.marquee.is_some() {
                        if !lbtn_down {
                            state.marquee = None;
                            need_paint = true;
                        } else if let Some((pane, ax, ay, was_active)) = state
                            .marquee
                            .as_ref()
                            .map(|m| (m.pane, m.anchor_x, m.anchor_content_y, m.active))
                        {
                            let layout = state.pane_layouts[pane].clone();
                            let lb = layout.list_bounds;
                            let mut scroll_y = state.panes.panes[pane].tab().scroll_y;
                            let curr_cy_raw = y - lb.top + scroll_y;
                            let should_activate =
                                was_active || (x - ax).abs().max((curr_cy_raw - ay).abs()) >= 4;
                            if should_activate {
                                if !was_active {
                                    state.hover_idx = None;
                                    need_set_cap = true;
                                }
                                let max_scroll = (layout.content_total_h - layout.content_view_h).max(0);
                                if y < lb.top + 18 {
                                    scroll_y = (scroll_y - 14).max(0);
                                    state.panes.panes[pane].tab_mut().scroll_y = scroll_y;
                                } else if y > lb.bottom - 18 {
                                    scroll_y = (scroll_y + 14).min(max_scroll);
                                    state.panes.panes[pane].tab_mut().scroll_y = scroll_y;
                                }
                                let cx = x.clamp(lb.left, lb.right);
                                let cy = (y.clamp(lb.top, lb.bottom) - lb.top + scroll_y).max(0);
                                if let Some(m) = state.marquee.as_mut() {
                                    m.active = true;
                                    m.curr_x = cx;
                                    m.curr_content_y = cy;
                                }
                                update_marquee_selection(state, pane);
                                need_paint = true;
                            }
                        }
                    } else if state.sidebar_dragging_idx.is_some() {
                        if !lbtn_down {
                            state.sidebar_dragging_idx = None;
                            state.sidebar_drag_insert_idx = None;
                            need_paint = true;
                        } else {
                            let slot = compute_quick_insert_slot(&state.sidebar_quick_rects, y);
                            if state.sidebar_drag_insert_idx != Some(slot) {
                                state.sidebar_drag_insert_idx = Some(slot);
                                need_paint = true;
                            }
                        }
                    } else {
                        if lbtn_down {
                            if let Some((sx, sy, qi, _)) = state.sidebar_drag_candidate {
                                if (x - sx).abs().max((y - sy).abs()) >= 5 {
                                    state.sidebar_drag_candidate = None;
                                    state.sidebar_dragging_idx = Some(qi);
                                    state.sidebar_drag_insert_idx = Some(
                                        compute_quick_insert_slot(&state.sidebar_quick_rects, y),
                                    );
                                    state.hover_idx = None;
                                    need_set_cap = true;
                                    need_paint = true;
                                }
                            } else if let Some((sx, sy, pane, row)) = state.drag_candidate {
                                if (x - sx).abs().max((y - sy).abs()) >= 6 {
                                    state.drag_candidate = None;
                                    state.drag_pending_collapse = None;
                                    state.panes.set_active_pane(pane);
                                    if !state.tab().selected.contains(&row) {
                                        select_single(state.tab_mut(), row);
                                    }
                                    let paths = collect_selected_paths(state);
                                    if !paths.is_empty() {
                                        drag_paths = Some(paths);
                                    }
                                }
                            }
                        } else {
                            if state.drag_candidate.is_some() {
                                state.drag_candidate = None;
                                state.drag_pending_collapse = None;
                            }
                            state.sidebar_drag_candidate = None;
                        }

                        if drag_paths.is_none() && state.sidebar_dragging_idx.is_none() {
                            let found = hit_test(&state.hitboxes, x, y);
                            if state.hover_idx != found {
                                state.hover_idx = found;
                                need_paint = true;
                            }
                        }
                    }
                }
            }

            if need_set_cap {
                SetCapture(hwnd);
            }
            if need_paint {
                let _ = InvalidateRect(hwnd, None, false);
            }
            if let Some(paths) = drag_paths {
                let eff = start_drag_drop(&paths);
                {
                    let mut guard = STATE.lock();
                    if let Some(state) = guard.as_mut() {
                        state.drop_hover_hitbox = None;
                        state.drop_hover_pane_bg = None;
                    }
                }
                if eff != DROPEFFECT_NONE {
                    refresh_all_dir_tabs_outside_lock();
                }
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            TRACKING_LEAVE.with(|t| *t.borrow_mut() = false);
            let changed = {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    if state.hover_idx.is_some() {
                        state.hover_idx = None;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            let need_paint = {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    state.dragging_scrollbar = None;
                    state.dragging_splitter = false;
                    let had_marquee = state.marquee.take().is_some();
                    let had_sb_drag = state.sidebar_drag_candidate.is_some()
                        || state.sidebar_dragging_idx.is_some()
                        || state.sidebar_drag_insert_idx.is_some();
                    state.sidebar_drag_candidate = None;
                    state.sidebar_dragging_idx = None;
                    state.sidebar_drag_insert_idx = None;
                    had_sb_drag || had_marquee
                } else {
                    false
                }
            };
            if need_paint {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let mut release_cap = false;
            let mut need_watcher_sync = false;
            let mut changed = false;
            {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    if state.dragging_scrollbar.is_some() || state.dragging_splitter {
                        state.dragging_scrollbar = None;
                        state.dragging_splitter = false;
                        release_cap = true;
                    }
                    state.drag_candidate = None;
                    if let Some(m) = state.marquee.take() {
                        if m.active {
                            release_cap = true;
                            changed = true;
                        }
                    }
                    if let Some((pane, row)) = state.drag_pending_collapse.take() {
                        state.panes.set_active_pane(pane);
                        select_single(state.tab_mut(), row);
                        changed = true;
                    }
                    if let Some(from) = state.sidebar_dragging_idx.take() {
                        let slot = state.sidebar_drag_insert_idx.take().unwrap_or(from);
                        release_cap = true;
                        changed = true;
                        if reorder_quick_access(&mut state.quick_dirs, from, slot) {
                            save_quick_access(&state.quick_dirs);
                            state.status_note = Some("Reordered Quick Access".to_string());
                        }
                    } else if let Some((_, _, _, path)) = state.sidebar_drag_candidate.take() {
                        navigate_active_tab(state, Location::Dir(path));
                        need_watcher_sync = true;
                        changed = true;
                    }
                }
            }
            if release_cap {
                let _ = ReleaseCapture();
            }
            if need_watcher_sync {
                sync_watcher();
            }
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let is_ctrl = ctrl_down();
            let is_shift = shift_down();
            let mut destroy_win = false;
            let mut need_watcher_sync = false;
            let mut need_refresh_all = false;
            let mut set_cap = false;
            let mut launch_file: Option<String> = None;
            let mut deferred_rename: Option<(String, String)> = None;
            let mut deferred_new_folder: Option<String> = None;
            let mut deferred_extract: Option<(Vec<String>, bool)> = None;
            let mut deferred_undo: Option<UndoRecord> = None;
            let mut open_term_dir: Option<String> = None;
            let mut open_qs_dir: Option<Option<String>> = None;
            let mut open_settings_exe = false;
            let mut open_sort_menu: Option<(RECT, SortField, SortOrder, GroupBy)> = None;
            let mut open_compress_menu: Option<RECT> = None;
            let mut clip_copy: Option<(Vec<String>, bool)> = None;
            let mut do_paste_dest: Option<String> = None;
            let mut do_del: Option<(Vec<String>, bool)> = None;
            let mut deferred_theme: Option<ThemePreset> = None;

            {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    state.drag_candidate = None;
                    state.drag_pending_collapse = None;
                    state.marquee = None;
                    state.sidebar_drag_candidate = None;
                    state.sidebar_dragging_idx = None;
                    state.sidebar_drag_insert_idx = None;
                    let hit_idx = hit_test(&state.hitboxes, x, y);
                    let action = hit_idx.map(|i| state.hitboxes[i].action.clone());
                    if !matches!(action, Some(HitAction::AddressBox) | Some(HitAction::SearchBox))
                        && state.focus != TextFocus::None
                    {
                        if state.focus == TextFocus::InlineRename
                            || state.focus == TextFocus::SidebarRename
                        {
                            match commit_text_edit(state) {
                                DeferredTextAction::OpenFile(f) => launch_file = Some(f),
                                DeferredTextAction::RenameItem(old, new) => {
                                    deferred_rename = Some((old, new));
                                }
                                _ => {}
                            }
                        } else {
                            state.focus = TextFocus::None;
                        }
                    }

                    if let Some(act) = action {
                        match act {
                            HitAction::SettingsToggle => {
                                state.theme_picker_open = false;
                                open_settings_exe = true;
                            }
                            HitAction::ThemeOverlayBackdrop => {
                                state.theme_picker_open = false;
                            }
                            HitAction::ThemeOverlayModal => {}
                            HitAction::ThemeSelect(preset) => {
                                state.status_note = Some(format!("Theme: {}", preset.meta().name));
                                deferred_theme = Some(preset);
                            }
                            HitAction::PreviewBackdrop => {
                                state.preview.open = false;
                                state.preview.data = None;
                            }
                            HitAction::PreviewModal => {}
                            HitAction::TabSelect(i) => {
                                state.panes.active_mut().active_tab = i;
                                state.focus = TextFocus::None;
                                need_watcher_sync = true;
                            }
                            HitAction::TabClose(i) => {
                                destroy_win = close_tab(state, i);
                                need_watcher_sync = true;
                            }
                            HitAction::TabNew => {
                                let loc = state.tab().location.clone();
                                open_new_tab(state, loc, None);
                                need_watcher_sync = true;
                            }
                            HitAction::NavBack => {
                                if nav_back_active(state) {
                                    need_watcher_sync = true;
                                }
                            }
                            HitAction::NavForward => {
                                if nav_forward_active(state) {
                                    need_watcher_sync = true;
                                }
                            }
                            HitAction::NavUp => {
                                if let Some(p) = parent_location(&state.tab().location) {
                                    navigate_active_tab(state, p);
                                    need_watcher_sync = true;
                                }
                            }
                            HitAction::NavRefresh => refresh_active_tab(state),
                            HitAction::Breadcrumb(target) => {
                                if target == "__THIS_PC__" {
                                    navigate_active_tab(state, Location::ThisPc);
                                } else {
                                    navigate_active_tab(state, Location::Dir(target));
                                }
                                need_watcher_sync = true;
                            }
                            HitAction::AddressBox => {
                                state.focus = TextFocus::AddressEdit;
                                state.edit_buf = state.tab().location.address_text();
                                state.edit_cursor = state.edit_buf.chars().count();
                            }
                            HitAction::SearchBox => {
                                state.focus = TextFocus::FilterInput;
                                state.edit_buf = state.tab().filter_text.clone();
                                state.edit_cursor = state.edit_buf.chars().count();
                            }
                            HitAction::CmdNewFolder => {
                                if let Location::Dir(dir) = state.tab().location.clone() {
                                    deferred_new_folder = Some(dir);
                                }
                            }
                            HitAction::CmdExtract | HitAction::CmdExtractHere => {
                                let archives = collect_selected_archives(state);
                                if !archives.is_empty() {
                                    state.status_note = Some(extracting_status_message(&archives));
                                    deferred_extract = Some((
                                        archives,
                                        matches!(act, HitAction::CmdExtractHere),
                                    ));
                                }
                            }
                            HitAction::CmdCompressMenu => {
                                if let Some(idx) = hit_idx {
                                    open_compress_menu = Some(state.hitboxes[idx].rect);
                                }
                            }
                            HitAction::CmdCut => {
                                let p = collect_selected_paths(state);
                                if !p.is_empty() {
                                    clip_copy = Some((p, true));
                                }
                            }
                            HitAction::CmdCopy => {
                                let p = collect_selected_paths(state);
                                if !p.is_empty() {
                                    clip_copy = Some((p, false));
                                }
                            }
                            HitAction::CmdPaste => {
                                if let Location::Dir(dest) = state.tab().location.clone() {
                                    do_paste_dest = Some(dest);
                                }
                            }
                            HitAction::CmdRename => start_inline_rename(state),
                            HitAction::CmdDelete => {
                                let p = collect_selected_paths(state);
                                if !p.is_empty() {
                                    do_del = Some((p, is_shift));
                                }
                            }
                            HitAction::CmdUndo => {
                                if let Some(rec) = state.undo_stack.pop() {
                                    state.status_note = Some(format!("Undoing: {}", rec.label));
                                    deferred_undo = Some(rec);
                                } else {
                                    state.status_note = Some("Nothing to undo".to_string());
                                }
                            }
                            HitAction::CmdSortMenu => {
                                if let Some(idx) = hit_idx {
                                    let tab = state.tab();
                                    open_sort_menu = Some((
                                        state.hitboxes[idx].rect,
                                        tab.sort_field,
                                        tab.sort_order,
                                        tab.group_by,
                                    ));
                                }
                            }
                            HitAction::CmdViewMode => {
                                let tab = state.tab_mut();
                                tab.view_mode = tab.view_mode.toggled();
                                tab.scroll_y = 0;
                                rebuild_filtered_indices(tab);
                                state.status_note = Some(match tab.view_mode {
                                    ViewMode::Details => "View: Details".to_string(),
                                    ViewMode::ThumbnailGrid => "View: Thumbnail Grid".to_string(),
                                });
                            }
                            HitAction::CmdDualPane => {
                                toggle_dual_pane_in_state(state);
                                need_watcher_sync = true;
                            }
                            HitAction::CmdToggleHidden => {
                                state.show_hidden = !state.show_hidden;
                                need_refresh_all = true;
                            }
                            HitAction::CmdSessionToggle => {
                                state.restore_session = !state.restore_session;
                                state.status_note = Some(if state.restore_session {
                                    "Session restore: On".to_string()
                                } else {
                                    "Session restore: Off".to_string()
                                });
                            }
                            HitAction::CmdTerminal => {
                                open_term_dir = Some(match &state.tab().location {
                                    Location::Dir(d) => d.clone(),
                                    Location::ThisPc => "C:\\".to_string(),
                                });
                            }
                            HitAction::CmdQuickSearch => {
                                open_qs_dir = Some(match &state.tab().location {
                                    Location::Dir(d) if !is_wsl_root(d) => Some(d.clone()),
                                    _ => None,
                                });
                            }
                            HitAction::SidebarItem(path) => {
                                if path == "__THIS_PC__" {
                                    navigate_active_tab(state, Location::ThisPc);
                                } else {
                                    navigate_active_tab(state, Location::Dir(path));
                                }
                                need_watcher_sync = true;
                            }
                            HitAction::SidebarQuickItem(qi, path) => {
                                if state.quick_dirs.len() > 1 {
                                    state.sidebar_drag_candidate = Some((x, y, qi, path));
                                } else {
                                    navigate_active_tab(state, Location::Dir(path));
                                    need_watcher_sync = true;
                                }
                            }
                            HitAction::SidebarPinCurrent => {
                                if let Location::Dir(dir) = state.tab().location.clone() {
                                    if !is_wsl_root(&dir)
                                        && pin_quick_access(&mut state.quick_dirs, None, &dir)
                                    {
                                        save_quick_access(&state.quick_dirs);
                                        let label = folder_display_name(&dir);
                                        state.status_note =
                                            Some(format!("Pinned \"{label}\" to Quick Access"));
                                    }
                                }
                            }
                            HitAction::SidebarQuickAccessDropZone => {}
                            HitAction::PaneFocus(pane) => {
                                state.panes.set_active_pane(pane);
                            }
                            HitAction::PaneSplitter => {
                                state.dragging_splitter = true;
                                set_cap = true;
                            }
                            HitAction::ColumnSort(pane, field) => {
                                state.panes.set_active_pane(pane);
                                let key = folder_sort_key(&state.tab().location);
                                let view = {
                                    let tab = state.tab_mut();
                                    if tab.sort_field == field {
                                        tab.sort_order = tab.sort_order.flipped();
                                    } else {
                                        tab.sort_field = field;
                                        tab.sort_order = default_order_for_field(field);
                                    }
                                    rebuild_filtered_indices(tab);
                                    (tab.sort_field, tab.sort_order, tab.group_by)
                                };
                                state.folder_views.insert(key, view);
                            }
                            HitAction::GroupToggle(pane, key) => {
                                state.panes.set_active_pane(pane);
                                let tab = state.tab_mut();
                                if !tab.collapsed_groups.remove(&key) {
                                    tab.collapsed_groups.insert(key);
                                }
                                tab.selected.clear();
                                tab.focused_idx = None;
                                tab.anchor_idx = None;
                                rebuild_filtered_indices(tab);
                            }
                            HitAction::ListRow(pane, row) => {
                                state.panes.set_active_pane(pane);
                                let layout = state.pane_layouts[pane].clone();
                                let (was_sel, base_selected, view_mode, scroll_y, need_collapse) = {
                                    let tab = state.tab_mut();
                                    let was_sel = tab.selected.contains(&row);
                                    let base_selected = if is_ctrl {
                                        tab.selected.clone()
                                    } else {
                                        HashSet::new()
                                    };
                                    let mut need_collapse = false;
                                    if is_shift {
                                        select_range(tab, row);
                                    } else if is_ctrl {
                                        if was_sel {
                                            tab.selected.remove(&row);
                                        } else {
                                            tab.selected.insert(row);
                                        }
                                        tab.anchor_idx = Some(row);
                                        tab.focused_idx = Some(row);
                                    } else if was_sel && tab.selected.len() > 1 {
                                        tab.focused_idx = Some(row);
                                        need_collapse = true;
                                    } else {
                                        select_single(tab, row);
                                    }
                                    (was_sel, base_selected, tab.view_mode, tab.scroll_y, need_collapse)
                                };
                                if need_collapse {
                                    state.drag_pending_collapse = Some((pane, row));
                                }
                                let allow_marquee = view_mode == ViewMode::Details
                                    && !is_shift
                                    && !was_sel
                                    && x > layout.name_col_right
                                    && layout.name_col_right > 0;
                                if allow_marquee {
                                    let cy = (y - layout.list_bounds.top + scroll_y).max(0);
                                    state.marquee = Some(MarqueeState {
                                        pane,
                                        anchor_x: x,
                                        anchor_content_y: cy,
                                        curr_x: x,
                                        curr_content_y: cy,
                                        additive: is_ctrl,
                                        base_selected,
                                        active: false,
                                    });
                                } else {
                                    state.drag_candidate = Some((x, y, pane, row));
                                }
                            }
                            HitAction::DriveCard(pane, i) => {
                                state.panes.set_active_pane(pane);
                                if let Some(d) = state.drives.get(i).cloned() {
                                    navigate_active_tab(state, Location::Dir(d.root));
                                    need_watcher_sync = true;
                                }
                            }
                            HitAction::QuickCard(pane, i) => {
                                state.panes.set_active_pane(pane);
                                if let Some((_, p)) = state.quick_dirs.get(i).cloned() {
                                    navigate_active_tab(state, Location::Dir(p));
                                    need_watcher_sync = true;
                                }
                            }
                            HitAction::ScrollbarTrack(pane) => {
                                state.panes.set_active_pane(pane);
                                state.dragging_scrollbar = Some(pane);
                                set_cap = true;
                            }
                        }
                    } else {
                        let mut target_pane = state.panes.active_pane;
                        if state.panes.enabled {
                            if rect_contains(&state.pane_layouts[1].bounds, x, y) {
                                state.panes.set_active_pane(1);
                                target_pane = 1;
                            } else if rect_contains(&state.pane_layouts[0].bounds, x, y) {
                                state.panes.set_active_pane(0);
                                target_pane = 0;
                            }
                        }
                        let lb = state.pane_layouts[target_pane].list_bounds;
                        let is_dir = state.panes.panes[target_pane].tab().location != Location::ThisPc;
                        let base_selected = if is_ctrl {
                            state.panes.panes[target_pane].tab().selected.clone()
                        } else {
                            state.tab_mut().selected.clear();
                            HashSet::new()
                        };
                        if is_dir && rect_contains(&lb, x, y) {
                            let scroll_y = state.panes.panes[target_pane].tab().scroll_y;
                            let cy = (y - lb.top + scroll_y).max(0);
                            state.marquee = Some(MarqueeState {
                                pane: target_pane,
                                anchor_x: x,
                                anchor_content_y: cy,
                                curr_x: x,
                                curr_content_y: cy,
                                additive: is_ctrl,
                                base_selected,
                                active: false,
                            });
                        }
                    }
                }
            }

            if need_watcher_sync {
                sync_watcher();
            }
            if need_refresh_all {
                refresh_all_dir_tabs_outside_lock();
            }
            if set_cap {
                let _ = SetCapture(hwnd);
            }
            if let Some((old, new)) = deferred_rename {
                spawn_rename_item(hwnd, old, new);
            }
            if let Some(dir) = deferred_new_folder {
                spawn_new_folder(hwnd, dir);
            }
            if let Some((archives, here)) = deferred_extract {
                spawn_extract_archives(hwnd, archives, here);
            }
            if let Some(rec) = deferred_undo {
                spawn_undo_action(hwnd, rec);
            }
            if let Some((paths, is_cut)) = clip_copy {
                let res = clipboard_set_files(hwnd, &paths, is_cut);
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    state.status_note = Some(match res {
                        Ok(()) => format!(
                            "{} {} item(s) to clipboard",
                            if is_cut { "Cut" } else { "Copied" },
                            paths.len()
                        ),
                        Err(e) => e,
                    });
                }
            }
            if let Some(dest) = do_paste_dest {
                if let Some((sources, is_move)) = clipboard_get_files(hwnd) {
                    spawn_clipboard_paste(hwnd, dest, sources, is_move);
                } else {
                    let mut guard = STATE.lock();
                    if let Some(state) = guard.as_mut() {
                        state.status_note = Some("Clipboard has no files".to_string());
                    }
                }
            }
            if let Some((paths, perm)) = do_del {
                spawn_delete_paths(hwnd, paths, perm);
            }
            if let Some(preset) = deferred_theme {
                save_shared_theme_preset(preset);
                apply_theme_preset(hwnd, preset, None);
                save_window_state_now(hwnd);
                let theme_msg = WINLITE_THEME_MSG.load(Ordering::Relaxed);
                if theme_msg != 0 {
                    let _ = PostMessageW(HWND_BROADCAST, theme_msg, WPARAM(0), LPARAM(0));
                }
            }
            if let Some(f) = launch_file {
                shell_open_async(f, None);
            }
            if let Some(d) = open_term_dir {
                open_terminal_async(d);
            }
            if let Some(opt_dir) = open_qs_dir {
                open_quicksearch_scoped_async(hwnd, opt_dir);
            }
            if open_settings_exe {
                let exe = std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.join("win-lite-settings.exe")))
                    .filter(|p| p.exists());
                if let Some(path) = exe {
                    shell_open_async(path.to_string_lossy().into_owned(), None);
                } else {
                    let mut guard = STATE.lock();
                    if let Some(state) = guard.as_mut() {
                        state.theme_picker_open = !state.theme_picker_open;
                        state.theme_picker_scroll = 0;
                        if state.theme_picker_open {
                            state.preview.open = false;
                            state.preview.data = None;
                        }
                    }
                }
            }
            if let Some((rc, sf, so, gb)) = open_sort_menu {
                let mut pt = POINT { x: rc.left, y: rc.bottom };
                let _ = ClientToScreen(hwnd, &mut pt);
                show_sort_menu(hwnd, pt, sf, so, gb);
            }
            if let Some(rc) = open_compress_menu {
                let mut pt = POINT { x: rc.left, y: rc.bottom };
                let _ = ClientToScreen(hwnd, &mut pt);
                show_compress_menu(hwnd, pt);
            }
            if destroy_win {
                let _ = DestroyWindow(hwnd);
            } else {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut launch_file: Option<String> = None;
            let mut need_watcher_sync = false;
            let mut repaint = false;
            {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    if state.preview.open || state.theme_picker_open {
                        return LRESULT(0);
                    }
                    if let Some(idx) = hit_test(&state.hitboxes, x, y) {
                        if let HitAction::ListRow(pane, row) = state.hitboxes[idx].action.clone() {
                            state.panes.set_active_pane(pane);
                            launch_file = activate_selected_row(state, row);
                            if launch_file.is_none() {
                                need_watcher_sync = true;
                            }
                            repaint = true;
                        }
                    }
                }
            }
            if need_watcher_sync {
                sync_watcher();
            }
            if let Some(f) = launch_file {
                shell_open_async(f, None);
            }
            if repaint {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut destroy_win = false;
            let mut need_watcher_sync = false;
            {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    if state.preview.open || state.theme_picker_open {
                        return LRESULT(0);
                    }
                    if let Some(idx) = hit_test(&state.hitboxes, x, y) {
                        match state.hitboxes[idx].action.clone() {
                            HitAction::TabSelect(i) => {
                                destroy_win = close_tab(state, i);
                                need_watcher_sync = true;
                            }
                            HitAction::ListRow(pane, row) => {
                                state.panes.set_active_pane(pane);
                                if let Some(&ei) = state.tab().filtered_indices.get(row) {
                                    if state.tab().entries[ei].is_dir {
                                        let path = state.tab().entries[ei].path.clone();
                                        open_new_tab(state, Location::Dir(path), None);
                                        need_watcher_sync = true;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            if need_watcher_sync {
                sync_watcher();
            }
            if destroy_win {
                let _ = DestroyWindow(hwnd);
            } else {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            let ctrl = (wparam.0 & MK_CONTROL) != 0 || ctrl_down();
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let scale = dpi_scale(hwnd);
            let (need_paint, zoom_changed) = {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    let now_ms = state.started_at.elapsed().as_millis() as u64;
                    let rh = row_height_px(scale, state.zoom_scale) as f32;
                    let eff_ctrl = ctrl && !state.preview.open && !state.theme_picker_open;
                    let action = state
                        .gestures
                        .on_vwheel(delta, rh, eff_ctrl, state.zoom_scale, now_ms);
                    if state.preview.open {
                        match action {
                            WheelAction::ScrollY(step) => {
                                let next_s = (state.preview.scroll_y + step).max(0);
                                if next_s != state.preview.scroll_y {
                                    state.preview.scroll_y = next_s;
                                    (true, false)
                                } else {
                                    (false, false)
                                }
                            }
                            _ => (false, false),
                        }
                    } else if state.theme_picker_open {
                        match action {
                            WheelAction::ScrollY(step) => {
                                let next_s = (state.theme_picker_scroll + step).max(0);
                                if next_s != state.theme_picker_scroll {
                                    state.theme_picker_scroll = next_s;
                                    (true, false)
                                } else {
                                    (false, false)
                                }
                            }
                            _ => (false, false),
                        }
                    } else {
                        match action {
                            WheelAction::ScrollY(step) => {
                                if rect_contains(&state.sidebar_rect, pt.x, pt.y) {
                                    let sb_h = (state.sidebar_rect.bottom - state.sidebar_rect.top).max(1);
                                    let max_sb = (state.sidebar_content_h - sb_h).max(0);
                                    let next_sb = (state.sidebar_scroll_y + step).clamp(0, max_sb);
                                    if next_sb != state.sidebar_scroll_y {
                                        state.sidebar_scroll_y = next_sb;
                                        (true, false)
                                    } else {
                                        (false, false)
                                    }
                                } else {
                                    let target_pane = if state.panes.enabled
                                        && rect_contains(&state.pane_layouts[1].bounds, pt.x, pt.y)
                                    {
                                        1
                                    } else {
                                        0
                                    };
                                    let layout = &state.pane_layouts[target_pane];
                                    let max_scroll =
                                        (layout.content_total_h - layout.content_view_h).max(0);
                                    let tab = state.panes.panes[target_pane].tab_mut();
                                    let next_s = (tab.scroll_y + step).clamp(0, max_scroll);
                                    if next_s != tab.scroll_y {
                                        tab.scroll_y = next_s;
                                        (true, false)
                                    } else {
                                        (false, false)
                                    }
                                }
                            }
                            WheelAction::Zoom(next) => {
                                let changed = (next - state.zoom_scale).abs() > 0.001;
                                state.zoom_scale = next;
                                state.status_note =
                                    Some(format!("Zoom: {}%", (next * 100.0).round() as i32));
                                (true, changed)
                            }
                            WheelAction::None => (false, false),
                        }
                    }
                } else {
                    (false, false)
                }
            };
            if zoom_changed {
                save_window_state_now(hwnd);
            }
            if need_paint {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSEHWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            let navigated = {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    if state.preview.open || state.theme_picker_open {
                        false
                    } else {
                        let now_ms = state.started_at.elapsed().as_millis() as u64;
                        match state.gestures.on_hwheel(delta, now_ms) {
                            NavAction::Back => nav_back_active(state),
                            NavAction::Forward => nav_forward_active(state),
                            NavAction::None => false,
                        }
                    }
                } else {
                    false
                }
            };
            if navigated {
                sync_watcher();
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_XBUTTONDOWN => {
            let xbtn = ((wparam.0 >> 16) & 0xFFFF) as u16;
            if xbtn == XBUTTON1 || xbtn == XBUTTON2 {
                LRESULT(1)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_XBUTTONUP => {
            let xbtn = ((wparam.0 >> 16) & 0xFFFF) as u16;
            if xbtn == XBUTTON1 || xbtn == XBUTTON2 {
                let navigated = {
                    let mut guard = STATE.lock();
                    if let Some(state) = guard.as_mut() {
                        if state.preview.open || state.theme_picker_open {
                            false
                        } else if xbtn == XBUTTON1 {
                            nav_back_active(state)
                        } else {
                            nav_forward_active(state)
                        }
                    } else {
                        false
                    }
                };
                if navigated {
                    sync_watcher();
                    let _ = InvalidateRect(hwnd, None, false);
                }
                LRESULT(1)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_APPCOMMAND => {
            let cmd = ((lparam.0 as usize) >> 16) & 0x0FFF;
            let mut handled = true;
            let mut need_paint = false;
            let mut need_watcher_sync = false;
            {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    if state.preview.open || state.theme_picker_open {
                        handled = false;
                    } else {
                        match cmd {
                            APPCOMMAND_BROWSER_BACKWARD => {
                                if nav_back_active(state) {
                                    need_paint = true;
                                    need_watcher_sync = true;
                                }
                            }
                            APPCOMMAND_BROWSER_FORWARD => {
                                if nav_forward_active(state) {
                                    need_paint = true;
                                    need_watcher_sync = true;
                                }
                            }
                            APPCOMMAND_BROWSER_REFRESH => {
                                refresh_active_tab(state);
                                need_paint = true;
                            }
                            APPCOMMAND_BROWSER_SEARCH => {
                                state.focus = TextFocus::FilterInput;
                                state.edit_buf = state.tab().filter_text.clone();
                                state.edit_cursor = state.edit_buf.chars().count();
                                need_paint = true;
                            }
                            _ => handled = false,
                        }
                    }
                } else {
                    handled = false;
                }
            }
            if need_watcher_sync {
                sync_watcher();
            }
            if need_paint {
                let _ = InvalidateRect(hwnd, None, false);
            }
            if handled {
                LRESULT(1)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_GESTURE => {
            let api = gesture_api();
            let Some(get_gi) = api.get_gesture_info else {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            };
            let mut gi = GestureInfo {
                cb_size: size_of::<GestureInfo>() as u32,
                dw_flags: 0,
                dw_id: 0,
                hwnd_target: HWND::default(),
                pts_location: GesturePoints { x: 0, y: 0 },
                dw_instance_id: 0,
                dw_sequence_id: 0,
                ull_arguments: 0,
                cb_extra_args: 0,
            };
            if !get_gi(lparam.0, &mut gi).as_bool() {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            let mut handled = false;
            let mut need_paint = false;
            let mut need_watcher_sync = false;
            let mut zoom_changed = false;
            {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    let act = match gi.dw_id {
                        GID_PAN => {
                            handled = true;
                            state.gestures.on_pan_gesture(
                                gi.dw_flags,
                                gi.pts_location.x as i32,
                                gi.pts_location.y as i32,
                            )
                        }
                        GID_ZOOM => {
                            handled = true;
                            if state.preview.open || state.theme_picker_open {
                                GestureAction::None
                            } else {
                                state.gestures.on_zoom_gesture(
                                    gi.dw_flags,
                                    gi.ull_arguments,
                                    state.zoom_scale,
                                )
                            }
                        }
                        _ => GestureAction::None,
                    };
                    if state.preview.open {
                        if let GestureAction::ScrollY(step) = act {
                            let next_s = (state.preview.scroll_y + step).max(0);
                            if next_s != state.preview.scroll_y {
                                state.preview.scroll_y = next_s;
                                need_paint = true;
                            }
                        }
                    } else if state.theme_picker_open {
                        if let GestureAction::ScrollY(step) = act {
                            let next_s = (state.theme_picker_scroll + step).max(0);
                            if next_s != state.theme_picker_scroll {
                                state.theme_picker_scroll = next_s;
                                need_paint = true;
                            }
                        }
                    } else {
                        match act {
                            GestureAction::ScrollY(step) => {
                                let pane_idx = state.active_pane_idx();
                                let layout = &state.pane_layouts[pane_idx];
                                let max_scroll =
                                    (layout.content_total_h - layout.content_view_h).max(0);
                                let tab = state.panes.panes[pane_idx].tab_mut();
                                let next_s = (tab.scroll_y + step).clamp(0, max_scroll);
                                if next_s != tab.scroll_y {
                                    tab.scroll_y = next_s;
                                    need_paint = true;
                                }
                            }
                            GestureAction::Back => {
                                if nav_back_active(state) {
                                    need_paint = true;
                                    need_watcher_sync = true;
                                }
                            }
                            GestureAction::Forward => {
                                if nav_forward_active(state) {
                                    need_paint = true;
                                    need_watcher_sync = true;
                                }
                            }
                            GestureAction::Zoom(next) => {
                                if (next - state.zoom_scale).abs() > 0.001 {
                                    state.zoom_scale = next;
                                    zoom_changed = true;
                                }
                                state.status_note = Some(format!(
                                    "Zoom: {}%",
                                    (state.zoom_scale * 100.0).round() as i32
                                ));
                                need_paint = true;
                            }
                            GestureAction::None => {}
                        }
                    }
                }
            }
            if zoom_changed {
                save_window_state_now(hwnd);
            }
            if need_watcher_sync {
                sync_watcher();
            }
            if need_paint {
                let _ = InvalidateRect(hwnd, None, false);
            }
            if handled {
                if let Some(close_gi) = api.close_gesture_info_handle {
                    let _ = close_gi(lparam.0);
                }
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_RBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut cursor_pt = POINT { x: 0, y: 0 };
            let _ = GetCursorPos(&mut cursor_pt);
            let mut sidebar_menu_info: Option<(Option<usize>, Option<String>, usize, bool)> = None;
            let (has_selection, dir_loc, selected_paths, view_cfg, pin_label, archive_label, need_paint) = {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    if state.preview.open || state.theme_picker_open {
                        return LRESULT(0);
                    }
                    let mut p = false;
                    let hit = hit_test(&state.hitboxes, x, y);
                    if let Some(idx) = hit {
                        match &state.hitboxes[idx].action {
                            HitAction::SidebarQuickItem(qi, path) => {
                                let quick_idx = *qi;
                                let item_path = path.clone();
                                state.sidebar_ctx_target =
                                    Some((Some(quick_idx), Some(item_path.clone())));
                                let can_pin_cur = matches!(&state.tab().location, Location::Dir(d) if !is_wsl_root(d) && !is_quick_access_pinned(&state.quick_dirs, d));
                                sidebar_menu_info = Some((
                                    Some(quick_idx),
                                    Some(item_path),
                                    state.quick_dirs.len(),
                                    can_pin_cur,
                                ));
                            }
                            HitAction::SidebarItem(path) => {
                                let item_path = path.clone();
                                state.sidebar_ctx_target = Some((None, Some(item_path.clone())));
                                let can_pin_cur = matches!(&state.tab().location, Location::Dir(d) if !is_wsl_root(d) && !is_quick_access_pinned(&state.quick_dirs, d));
                                sidebar_menu_info = Some((
                                    None,
                                    Some(item_path),
                                    state.quick_dirs.len(),
                                    can_pin_cur,
                                ));
                            }
                            HitAction::ListRow(pane, row) => {
                                let pane = *pane;
                                let row = *row;
                                state.panes.set_active_pane(pane);
                                if !state.tab().selected.contains(&row) {
                                    select_single(state.tab_mut(), row);
                                }
                                p = true;
                            }
                            HitAction::PaneFocus(pane) => {
                                let pane = *pane;
                                state.panes.set_active_pane(pane);
                                p = true;
                            }
                            _ => {}
                        }
                    }
                    if sidebar_menu_info.is_none() && rect_contains(&state.sidebar_rect, x, y) {
                        state.sidebar_ctx_target = Some((None, None));
                        let can_pin_cur = matches!(&state.tab().location, Location::Dir(d) if !is_wsl_root(d) && !is_quick_access_pinned(&state.quick_dirs, d));
                        sidebar_menu_info = Some((
                            None,
                            None,
                            state.quick_dirs.len(),
                            can_pin_cur,
                        ));
                    } else if hit.is_none() && state.panes.enabled {
                        if rect_contains(&state.pane_layouts[1].bounds, x, y) {
                            state.panes.set_active_pane(1);
                            p = true;
                        } else if rect_contains(&state.pane_layouts[0].bounds, x, y) {
                            state.panes.set_active_pane(0);
                            p = true;
                        }
                    }
                    state.last_rclick_pt = Some(cursor_pt);
                    let dir = match &state.tab().location {
                        Location::Dir(d) => Some(d.clone()),
                        Location::ThisPc => None,
                    };
                    let sel_entries = selected_entries(state.tab());
                    let pin_lbl = if sel_entries.len() == 1 && sel_entries[0].is_dir {
                        let d = &sel_entries[0].path;
                        if is_wsl_root(d) {
                            None
                        } else if is_quick_access_pinned(&state.quick_dirs, d) {
                            Some("Unpin from Quick Access")
                        } else {
                            Some("Pin to Quick Access")
                        }
                    } else if sel_entries.is_empty() {
                        if let Some(d) = dir.as_deref() {
                            if is_wsl_root(d) {
                                None
                            } else if is_quick_access_pinned(&state.quick_dirs, d) {
                                Some("Unpin Folder from Quick Access")
                            } else {
                                Some("Pin Folder to Quick Access")
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let sel = collect_selected_paths(state);
                    let archives = collect_selected_archives(state);
                    let archive_lbl = if archives.len() == 1 {
                        Some(format!("Extract to \"{}\\\"", archive_stem(&archives[0])))
                    } else if archives.len() > 1 {
                        Some(format!("Extract {} archives", archives.len()))
                    } else {
                        None
                    };
                    let view_cfg = (
                        state.tab().sort_field,
                        state.tab().sort_order,
                        state.tab().group_by,
                    );
                    (!sel.is_empty(), dir, sel, view_cfg, pin_lbl, archive_lbl, p)
                } else {
                    return LRESULT(0);
                }
            };
            if need_paint {
                let _ = InvalidateRect(hwnd, None, false);
            }
            if let Some((qidx, path_opt, qlen, can_pin_cur)) = sidebar_menu_info {
                show_sidebar_context_menu(
                    hwnd,
                    cursor_pt,
                    qidx,
                    path_opt.as_deref(),
                    qlen,
                    can_pin_cur,
                );
                return LRESULT(0);
            }
            if let Some(dir) = dir_loc {
                if shift_down() {
                    if shell_menu::show_shell_context_menu(
                        hwnd,
                        &selected_paths,
                        Some(&dir),
                        Some(cursor_pt),
                    ) {
                        refresh_all_dir_tabs_outside_lock();
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                } else {
                    show_context_menu(
                        hwnd,
                        has_selection,
                        view_cfg.0,
                        view_cfg.1,
                        view_cfg.2,
                        pin_label,
                        archive_label.as_deref(),
                    );
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = wparam.0 & 0xFFFF;
            let mut launch_file: Option<String> = None;
            let mut deferred_new_folder: Option<String> = None;
            let mut deferred_extract: Option<(Vec<String>, bool)> = None;
            let mut deferred_compress: Option<(String, Vec<String>, bool, ArchiveFormat)> = None;
            let mut deferred_preview: Option<(u64, FileEntry)> = None;
            let mut need_watcher_sync = false;
            let mut open_term_dir: Option<String> = None;
            let mut open_qs_dir: Option<Option<String>> = None;
            let mut open_settings_exe = false;
            let mut open_prop_path: Option<String> = None;
            let mut copy_path_str: Option<String> = None;
            let mut clip_copy: Option<(Vec<String>, bool)> = None;
            let mut do_paste_dest: Option<String> = None;
            let mut do_del: Option<(Vec<String>, bool)> = None;
            let mut more_options_target: Option<(Vec<String>, Option<String>, Option<POINT>)> =
                None;

            {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    match cmd {
                        CMD_OPEN => {
                            if let Some(row) = state.tab().focused_idx {
                                launch_file = activate_selected_row(state, row);
                                if launch_file.is_none() {
                                    need_watcher_sync = true;
                                }
                            }
                        }
                        CMD_QUICKLOOK => {
                            deferred_preview = queue_preview_for_selection(state);
                        }
                        CMD_OPEN_NEW_TAB => {
                            let first_dir = selected_entries(state.tab())
                                .into_iter()
                                .find(|e| e.is_dir)
                                .map(|e| e.path.clone());
                            if let Some(p) = first_dir {
                                open_new_tab(state, Location::Dir(p), None);
                                need_watcher_sync = true;
                            }
                        }
                        CMD_TERMINAL => {
                            open_term_dir = selected_entries(state.tab())
                                .into_iter()
                                .find(|e| e.is_dir)
                                .map(|e| e.path.clone())
                                .or_else(|| match &state.tab().location {
                                    Location::Dir(d) => Some(d.clone()),
                                    Location::ThisPc => None,
                                });
                        }
                        CMD_QUICKSEARCH => {
                            open_qs_dir = Some(
                                selected_entries(state.tab())
                                    .into_iter()
                                    .find(|e| e.is_dir && !is_wsl_root(&e.path))
                                    .map(|e| e.path.clone())
                                    .or_else(|| match &state.tab().location {
                                        Location::Dir(d) if !is_wsl_root(d) => Some(d.clone()),
                                        _ => None,
                                    }),
                            );
                        }
                        CMD_WINLITE_SETTINGS => {
                            open_settings_exe = true;
                        }
                        CMD_CUT => {
                            let p = collect_selected_paths(state);
                            if !p.is_empty() {
                                clip_copy = Some((p, true));
                            }
                        }
                        CMD_COPY => {
                            let p = collect_selected_paths(state);
                            if !p.is_empty() {
                                clip_copy = Some((p, false));
                            }
                        }
                        CMD_PASTE => {
                            if let Location::Dir(dest) = state.tab().location.clone() {
                                do_paste_dest = Some(dest);
                            }
                        }
                        CMD_COPY_PATH => {
                            let joined: Vec<String> = collect_selected_paths(state);
                            if !joined.is_empty() {
                                copy_path_str = Some(joined.join("\r\n"));
                                state.status_note = Some("Path copied".to_string());
                            }
                        }
                        CMD_NEW_FOLDER => {
                            if let Location::Dir(dir) = state.tab().location.clone() {
                                deferred_new_folder = Some(dir);
                            }
                        }
                        CMD_EXTRACT | CMD_EXTRACT_HERE => {
                            let archives = collect_selected_archives(state);
                            if !archives.is_empty() {
                                state.status_note = Some(extracting_status_message(&archives));
                                deferred_extract = Some((archives, cmd == CMD_EXTRACT_HERE));
                            }
                        }
                        CMD_COMPRESS_ZIP | CMD_COMPRESS_7Z | CMD_COMPRESS_TAR_GZ => {
                            let fmt = match cmd {
                                CMD_COMPRESS_7Z => ArchiveFormat::SevenZ,
                                CMD_COMPRESS_TAR_GZ => ArchiveFormat::TarGz,
                                _ => ArchiveFormat::Zip,
                            };
                            if let Location::Dir(dir) = state.tab().location.clone() {
                                let sel = selected_entries(state.tab());
                                if !sel.is_empty() {
                                    let single_is_dir = sel.len() == 1 && sel[0].is_dir;
                                    let paths: Vec<String> =
                                        sel.into_iter().map(|e| e.path.clone()).collect();
                                    state.status_note = Some(format!(
                                        "Compressing {} item(s) to {}...",
                                        paths.len(),
                                        fmt.label()
                                    ));
                                    deferred_compress = Some((dir, paths, single_is_dir, fmt));
                                }
                            }
                        }
                        CMD_RENAME => start_inline_rename(state),
                        CMD_DELETE => {
                            let p = collect_selected_paths(state);
                            if !p.is_empty() {
                                do_del = Some((p, shift_down()));
                            }
                        }
                        CMD_PROPERTIES => {
                            open_prop_path = selected_entries(state.tab())
                                .first()
                                .map(|e| e.path.clone())
                                .or_else(|| match &state.tab().location {
                                    Location::Dir(d) => Some(d.clone()),
                                    Location::ThisPc => None,
                                });
                        }
                        CMD_REFRESH => refresh_active_tab(state),
                        CMD_SORT_NAME | CMD_SORT_MODIFIED | CMD_SORT_TYPE | CMD_SORT_SIZE => {
                            let new_field = match cmd {
                                CMD_SORT_NAME => SortField::Name,
                                CMD_SORT_MODIFIED => SortField::Modified,
                                CMD_SORT_TYPE => SortField::Type,
                                _ => SortField::Size,
                            };
                            let key = folder_sort_key(&state.tab().location);
                            let view = {
                                let tab = state.tab_mut();
                                if tab.sort_field != new_field {
                                    tab.sort_field = new_field;
                                    tab.sort_order = default_order_for_field(new_field);
                                }
                                rebuild_filtered_indices(tab);
                                (tab.sort_field, tab.sort_order, tab.group_by)
                            };
                            state.folder_views.insert(key, view);
                        }
                        CMD_SORT_ASC | CMD_SORT_DESC => {
                            let key = folder_sort_key(&state.tab().location);
                            let view = {
                                let tab = state.tab_mut();
                                tab.sort_order = if cmd == CMD_SORT_ASC {
                                    SortOrder::Asc
                                } else {
                                    SortOrder::Desc
                                };
                                rebuild_filtered_indices(tab);
                                (tab.sort_field, tab.sort_order, tab.group_by)
                            };
                            state.folder_views.insert(key, view);
                        }
                        CMD_GROUP_NONE | CMD_GROUP_NAME | CMD_GROUP_MODIFIED | CMD_GROUP_TYPE
                        | CMD_GROUP_SIZE => {
                            let new_group = match cmd {
                                CMD_GROUP_NAME => GroupBy::Name,
                                CMD_GROUP_MODIFIED => GroupBy::Modified,
                                CMD_GROUP_TYPE => GroupBy::Type,
                                CMD_GROUP_SIZE => GroupBy::Size,
                                _ => GroupBy::None,
                            };
                            let key = folder_sort_key(&state.tab().location);
                            let view = {
                                let tab = state.tab_mut();
                                if tab.group_by != new_group {
                                    tab.group_by = new_group;
                                    tab.collapsed_groups.clear();
                                }
                                rebuild_filtered_indices(tab);
                                (tab.sort_field, tab.sort_order, tab.group_by)
                            };
                            state.folder_views.insert(key, view);
                        }
                        CMD_MORE_OPTIONS => {
                            let dir = match &state.tab().location {
                                Location::Dir(d) => Some(d.clone()),
                                Location::ThisPc => None,
                            };
                            more_options_target = Some((
                                collect_selected_paths(state),
                                dir,
                                state.last_rclick_pt,
                            ));
                        }
                        CMD_PIN_TO_QUICK_ACCESS => {
                            let target_dir = {
                                let sel = selected_entries(state.tab());
                                if sel.len() == 1 && sel[0].is_dir {
                                    Some(sel[0].path.clone())
                                } else if sel.is_empty() {
                                    match &state.tab().location {
                                        Location::Dir(d) if !is_wsl_root(d) => Some(d.clone()),
                                        _ => None,
                                    }
                                } else {
                                    None
                                }
                            };
                            if let Some(dir) = target_dir {
                                let label = folder_display_name(&dir);
                                if is_quick_access_pinned(&state.quick_dirs, &dir) {
                                    if unpin_quick_access(&mut state.quick_dirs, &dir) {
                                        save_quick_access(&state.quick_dirs);
                                        state.status_note = Some(format!(
                                            "Unpinned \"{label}\" from Quick Access"
                                        ));
                                    }
                                } else if pin_quick_access(&mut state.quick_dirs, None, &dir) {
                                    save_quick_access(&state.quick_dirs);
                                    state.status_note =
                                        Some(format!("Pinned \"{label}\" to Quick Access"));
                                }
                            }
                        }
                        CMD_SB_OPEN_NEW_TAB => {
                            if let Some((_, Some(path))) = state.sidebar_ctx_target.clone() {
                                let loc = if path == "__THIS_PC__" {
                                    Location::ThisPc
                                } else {
                                    Location::Dir(path)
                                };
                                open_new_tab(state, loc, None);
                                need_watcher_sync = true;
                            }
                        }
                        CMD_SB_MOVE_UP => {
                            if let Some((Some(idx), _)) = state.sidebar_ctx_target {
                                if move_quick_access(&mut state.quick_dirs, idx, -1) {
                                    save_quick_access(&state.quick_dirs);
                                }
                            }
                        }
                        CMD_SB_MOVE_DOWN => {
                            if let Some((Some(idx), _)) = state.sidebar_ctx_target {
                                if move_quick_access(&mut state.quick_dirs, idx, 1) {
                                    save_quick_access(&state.quick_dirs);
                                }
                            }
                        }
                        CMD_SB_RENAME => {
                            if let Some((Some(idx), _)) = state.sidebar_ctx_target {
                                if let Some((name, _)) = state.quick_dirs.get(idx).cloned() {
                                    state.focus = TextFocus::SidebarRename;
                                    state.sidebar_rename_idx = Some(idx);
                                    state.edit_buf = name;
                                    state.edit_cursor = state.edit_buf.chars().count();
                                }
                            }
                        }
                        CMD_SB_UNPIN => {
                            if let Some((Some(idx), _)) = state.sidebar_ctx_target {
                                if idx < state.quick_dirs.len() {
                                    let (removed, _) = state.quick_dirs.remove(idx);
                                    save_quick_access(&state.quick_dirs);
                                    state.status_note = Some(format!(
                                        "Unpinned \"{removed}\" from Quick Access"
                                    ));
                                }
                            }
                        }
                        CMD_SB_PIN_CURRENT => {
                            if let Location::Dir(dir) = state.tab().location.clone() {
                                if !is_wsl_root(&dir)
                                    && pin_quick_access(&mut state.quick_dirs, None, &dir)
                                {
                                    save_quick_access(&state.quick_dirs);
                                    let label = folder_display_name(&dir);
                                    state.status_note =
                                        Some(format!("Pinned \"{label}\" to Quick Access"));
                                }
                            }
                        }
                        CMD_SB_RESET_DEFAULTS => {
                            state.quick_dirs = quick_access_dirs();
                            state.sidebar_rename_idx = None;
                            if state.focus == TextFocus::SidebarRename {
                                state.focus = TextFocus::None;
                            }
                            save_quick_access(&state.quick_dirs);
                            state.status_note = Some("Quick Access reset to defaults".to_string());
                        }
                        _ => {}
                    }
                }
            }

            if need_watcher_sync {
                sync_watcher();
            }
            if let Some(dir) = deferred_new_folder {
                spawn_new_folder(hwnd, dir);
            }
            if let Some((archives, here)) = deferred_extract {
                spawn_extract_archives(hwnd, archives, here);
            }
            if let Some((dir, paths, single_is_dir, fmt)) = deferred_compress {
                spawn_compress_paths(hwnd, dir, paths, single_is_dir, fmt);
            }
            if let Some((req_id, entry)) = deferred_preview {
                spawn_preview_load(hwnd, req_id, entry);
            }
            if let Some(txt) = copy_path_str {
                copy_text_to_clipboard(hwnd, &txt);
            }
            if let Some((paths, is_cut)) = clip_copy {
                let res = clipboard_set_files(hwnd, &paths, is_cut);
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    state.status_note = Some(match res {
                        Ok(()) => format!(
                            "{} {} item(s) to clipboard",
                            if is_cut { "Cut" } else { "Copied" },
                            paths.len()
                        ),
                        Err(e) => e,
                    });
                }
            }
            if let Some(dest) = do_paste_dest {
                if let Some((sources, is_move)) = clipboard_get_files(hwnd) {
                    spawn_clipboard_paste(hwnd, dest, sources, is_move);
                } else {
                    let mut guard = STATE.lock();
                    if let Some(state) = guard.as_mut() {
                        state.status_note = Some("Clipboard has no files".to_string());
                    }
                }
            }
            if let Some((paths, perm)) = do_del {
                spawn_delete_paths(hwnd, paths, perm);
            }
            if let Some(f) = launch_file {
                shell_open_async(f, None);
            }
            if let Some(d) = open_term_dir {
                open_terminal_async(d);
            }
            if let Some(opt_dir) = open_qs_dir {
                open_quicksearch_scoped_async(hwnd, opt_dir);
            }
            if open_settings_exe {
                let exe = std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.join("win-lite-settings.exe")))
                    .filter(|p| p.exists());
                if let Some(path) = exe {
                    shell_open_async(path.to_string_lossy().into_owned(), None);
                } else {
                    let mut guard = STATE.lock();
                    if let Some(state) = guard.as_mut() {
                        state.theme_picker_open = !state.theme_picker_open;
                        state.theme_picker_scroll = 0;
                        if state.theme_picker_open {
                            state.preview.open = false;
                            state.preview.data = None;
                        }
                    }
                }
            }
            if let Some(p) = open_prop_path {
                open_properties_async(hwnd, p);
            }
            if let Some((paths, dir_opt, pt_opt)) = more_options_target {
                if shell_menu::show_shell_context_menu(
                    hwnd,
                    &paths,
                    dir_opt.as_deref(),
                    pt_opt,
                ) {
                    refresh_all_dir_tabs_outside_lock();
                }
            }
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_EXPLORER_DRAG_OVER => {
            let mut pt = POINT {
                x: wparam.0 as isize as i32,
                y: lparam.0 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let changed = {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    let (_, new_hb, new_bg) = resolve_drop_target(state, pt.x, pt.y);
                    if state.drop_hover_hitbox != new_hb || state.drop_hover_pane_bg != new_bg {
                        state.drop_hover_hitbox = new_hb;
                        state.drop_hover_pane_bg = new_bg;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_EXPLORER_DRAG_LEAVE => {
            let changed = {
                let mut guard = STATE.lock();
                if let Some(state) = guard.as_mut() {
                    if state.drop_hover_hitbox.is_some() || state.drop_hover_pane_bg.is_some() {
                        state.drop_hover_hitbox = None;
                        state.drop_hover_pane_bg = None;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_EXPLORER_DROP => {
            let ptr = lparam.0 as *mut DropPayload;
            if !ptr.is_null() {
                let payload = Box::from_raw(ptr);
                let mut pt = POINT {
                    x: payload.screen_x,
                    y: payload.screen_y,
                };
                let _ = ScreenToClient(hwnd, &mut pt);
                let dest_opt = {
                    let mut guard = STATE.lock();
                    if let Some(state) = guard.as_mut() {
                        let (dest, _, _) = resolve_drop_target(state, pt.x, pt.y);
                        state.drop_hover_hitbox = None;
                        state.drop_hover_pane_bg = None;
                        dest
                    } else {
                        None
                    }
                };
                match dest_opt {
                    Some(DropTarget::CopyMoveToDir(dest)) => {
                        spawn_drop_files(
                            hwnd,
                            dest,
                            payload.files,
                            payload.ctrl_held,
                            payload.shift_held,
                        );
                    }
                    Some(DropTarget::PinToQuickAccess) => {
                        let dirs: Vec<String> = payload
                            .files
                            .into_iter()
                            .filter(|p| {
                                !is_wsl_root(p) && Path::new(&maybe_extended_path(p)).is_dir()
                            })
                            .collect();
                        let dir_count = dirs.len();
                        let mut guard = STATE.lock();
                        if let Some(state) = guard.as_mut() {
                            let mut pinned_count = 0usize;
                            let mut last_label = String::new();
                            for d in dirs {
                                if pin_quick_access(&mut state.quick_dirs, None, &d) {
                                    last_label = folder_display_name(&d);
                                    pinned_count += 1;
                                }
                            }
                            if pinned_count > 0 {
                                save_quick_access(&state.quick_dirs);
                                state.status_note = Some(if pinned_count == 1 {
                                    format!("Pinned \"{last_label}\" to Quick Access")
                                } else {
                                    format!("Pinned {pinned_count} folders to Quick Access")
                                });
                            } else if dir_count == 0 {
                                state.status_note =
                                    Some("Drop a folder onto Quick Access to pin it".to_string());
                            } else {
                                state.status_note =
                                    Some("Already pinned to Quick Access".to_string());
                            }
                        }
                    }
                    None => {}
                }
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let _ = BeginPaint(hwnd, &mut ps);
            paint_explorer_d2d(hwnd);
            let _ = ValidateRect(hwnd, None);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DESTROY => {
            save_window_state_now(hwnd);
            unregister_drop_target(hwnd);
            WATCHER.with(|cell| {
                if let Some(mgr) = cell.borrow_mut().as_mut() {
                    mgr.stop_all();
                }
            });
            save_current_session();
            let icons = {
                let mut guard = STATE.lock();
                guard.as_mut().map(|s| Arc::clone(&s.icons))
            };
            if let Some(ic) = icons {
                ic.clear();
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => {
            let theme_msg = WINLITE_THEME_MSG.load(Ordering::Relaxed);
            let cfg_msg = WINLITE_CONFIG_MSG.load(Ordering::Relaxed);
            if theme_msg != 0 && msg == theme_msg {
                let preset = load_shared_theme_preset().unwrap_or_default();
                apply_theme_preset(hwnd, preset, None);
                LRESULT(0)
            } else if cfg_msg != 0 && msg == cfg_msg {
                let quick_dirs = load_quick_access().unwrap_or_else(quick_access_dirs);
                {
                    let mut guard = STATE.lock();
                    if let Some(state) = guard.as_mut() {
                        state.quick_dirs = quick_dirs;
                        state.sidebar_rename_idx = None;
                        if state.focus == TextFocus::SidebarRename {
                            state.focus = TextFocus::None;
                        }
                    }
                }
                let _ = InvalidateRect(hwnd, None, false);
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
    }
}

unsafe fn show_explorer_menu(hwnd: HWND, pt: POINT, align: MenuAlign, items: &[MenuItem]) {
    let preset = {
        let guard = STATE.lock();
        guard.as_ref().map(|s| s.theme_preset).unwrap_or_default()
    };
    let sys_mode = theme::win::read_system_theme_mode();
    let accent = theme::win::read_dwm_accent_color();
    let _ = SetForegroundWindow(hwnd);
    if let Some(id) = show_popup_menu(hwnd, pt, align, preset, sys_mode, accent, items) {
        let _ = PostMessageW(hwnd, WM_COMMAND, WPARAM(id), LPARAM(0));
    }
}

unsafe fn show_sort_menu(
    hwnd: HWND,
    pt: POINT,
    field: SortField,
    order: SortOrder,
    group_by: GroupBy,
) {
    let items = [
        MenuItem::header("SORT BY"),
        MenuItem::action(CMD_SORT_NAME, "Name").with_checked(field == SortField::Name),
        MenuItem::action(CMD_SORT_MODIFIED, "Modified").with_checked(field == SortField::Modified),
        MenuItem::action(CMD_SORT_TYPE, "Type").with_checked(field == SortField::Type),
        MenuItem::action(CMD_SORT_SIZE, "Size").with_checked(field == SortField::Size),
        MenuItem::separator(),
        MenuItem::action(CMD_SORT_ASC, "Ascending").with_checked(order == SortOrder::Asc),
        MenuItem::action(CMD_SORT_DESC, "Descending").with_checked(order == SortOrder::Desc),
        MenuItem::separator(),
        MenuItem::header("GROUP BY"),
        MenuItem::action(CMD_GROUP_NONE, "None").with_checked(group_by == GroupBy::None),
        MenuItem::action(CMD_GROUP_NAME, "Name").with_checked(group_by == GroupBy::Name),
        MenuItem::action(CMD_GROUP_MODIFIED, "Modified").with_checked(group_by == GroupBy::Modified),
        MenuItem::action(CMD_GROUP_TYPE, "Type").with_checked(group_by == GroupBy::Type),
        MenuItem::action(CMD_GROUP_SIZE, "Size").with_checked(group_by == GroupBy::Size),
    ];
    show_explorer_menu(hwnd, pt, MenuAlign::TopLeft, &items);
}

unsafe fn show_compress_menu(hwnd: HWND, pt: POINT) {
    let items = [
        MenuItem::action(CMD_COMPRESS_ZIP, "ZIP archive (.zip)").with_glyph("\u{E8DE}"),
        MenuItem::action(CMD_COMPRESS_7Z, "7z archive (.7z)").with_glyph("\u{E8DE}"),
        MenuItem::action(CMD_COMPRESS_TAR_GZ, "TAR.GZ archive (.tar.gz)").with_glyph("\u{E8DE}"),
    ];
    show_explorer_menu(hwnd, pt, MenuAlign::TopLeft, &items);
}

unsafe fn show_sidebar_context_menu(
    hwnd: HWND,
    pt: POINT,
    quick_idx: Option<usize>,
    target_path: Option<&str>,
    quick_len: usize,
    can_pin_current: bool,
) {
    let mut items = Vec::with_capacity(8);
    if target_path.is_some() {
        items.push(MenuItem::action(CMD_SB_OPEN_NEW_TAB, "Open in new tab").with_glyph("\u{E8A7}"));
    }
    if let Some(idx) = quick_idx {
        if !items.is_empty() {
            items.push(MenuItem::separator());
        }
        if idx > 0 {
            items.push(MenuItem::action(CMD_SB_MOVE_UP, "Move up").with_glyph("\u{E74A}"));
        }
        if idx + 1 < quick_len {
            items.push(MenuItem::action(CMD_SB_MOVE_DOWN, "Move down").with_glyph("\u{E74B}"));
        }
        items.push(MenuItem::action(CMD_SB_RENAME, "Rename").with_glyph("\u{E8AC}"));
        items.push(MenuItem::action(CMD_SB_UNPIN, "Unpin").with_glyph("\u{E77A}"));
    }
    if can_pin_current {
        if !items.is_empty() {
            items.push(MenuItem::separator());
        }
        items.push(MenuItem::action(CMD_SB_PIN_CURRENT, "Pin current folder").with_glyph("\u{E718}"));
    }
    if items.is_empty() {
        return;
    }

    show_explorer_menu(hwnd, pt, MenuAlign::TopLeft, &items);
}

unsafe fn show_context_menu(
    hwnd: HWND,
    has_selection: bool,
    _field: SortField,
    _order: SortOrder,
    _group_by: GroupBy,
    pin_label: Option<&str>,
    archive_label: Option<&str>,
) {
    let mut items = Vec::with_capacity(16);
    if has_selection {
        items.push(MenuItem::action(CMD_OPEN, "Open").with_glyph("\u{E8E5}").with_shortcut("Enter"));
        items.push(MenuItem::action(CMD_QUICKLOOK, "Quick Look").with_glyph("\u{E890}").with_shortcut("Space"));
        items.push(MenuItem::action(CMD_OPEN_NEW_TAB, "Open in new tab").with_glyph("\u{E8A7}"));
        if let Some(extract_lbl) = archive_label {
            items.push(MenuItem::separator());
            items.push(MenuItem::action(CMD_EXTRACT, extract_lbl).with_glyph("\u{E898}"));
            items.push(MenuItem::action(CMD_EXTRACT_HERE, "Extract here").with_glyph("\u{E8B7}"));
        }
        items.push(MenuItem::action(CMD_COMPRESS_ZIP, "Compress to ZIP").with_glyph("\u{E8DE}"));
        items.push(MenuItem::action(CMD_COMPRESS_7Z, "Compress to 7z").with_glyph("\u{E8DE}"));
        if let Some(lbl) = pin_label {
            items.push(MenuItem::action(CMD_PIN_TO_QUICK_ACCESS, lbl).with_glyph("\u{E718}"));
        }
        items.push(MenuItem::separator());
        items.push(MenuItem::action(CMD_CUT, "Cut").with_glyph("\u{E8C6}").with_shortcut("Ctrl+X"));
        items.push(MenuItem::action(CMD_COPY, "Copy").with_glyph("\u{E8C8}").with_shortcut("Ctrl+C"));
        items.push(MenuItem::action(CMD_COPY_PATH, "Copy path").with_glyph("\u{E71B}"));
        items.push(MenuItem::action(CMD_RENAME, "Rename").with_glyph("\u{E8AC}").with_shortcut("F2"));
        items.push(
            MenuItem::action(CMD_DELETE, "Delete")
                .with_glyph("\u{E74D}")
                .with_shortcut("Del")
                .with_danger(true),
        );
        items.push(MenuItem::separator());
        items.push(MenuItem::action(CMD_PROPERTIES, "Properties").with_glyph("\u{E946}"));
        items.push(MenuItem::action(CMD_MORE_OPTIONS, "More options").with_glyph("\u{E712}").with_shortcut("Shift+RClick"));
    } else {
        items.push(MenuItem::action(CMD_NEW_FOLDER, "New folder").with_glyph("\u{E8F4}").with_shortcut("Ctrl+Shift+N"));
        items.push(MenuItem::action(CMD_PASTE, "Paste").with_glyph("\u{E77F}").with_shortcut("Ctrl+V"));
        items.push(MenuItem::action(CMD_REFRESH, "Refresh").with_glyph("\u{E72C}").with_shortcut("F5"));
        items.push(MenuItem::separator());
        items.push(MenuItem::action(CMD_QUICKSEARCH, "QuickSearch here").with_glyph("\u{E721}"));
        items.push(MenuItem::action(CMD_TERMINAL, "Open Terminal").with_glyph("\u{E756}"));
        items.push(MenuItem::separator());
        items.push(MenuItem::action(CMD_WINLITE_SETTINGS, "Win-Lite Settings").with_glyph("\u{E713}"));
        items.push(MenuItem::action(CMD_MORE_OPTIONS, "More options").with_glyph("\u{E712}"));
    }

    let mut pt = POINT { x: 0, y: 0 };
    let _ = GetCursorPos(&mut pt);
    show_explorer_menu(hwnd, pt, MenuAlign::TopLeft, &items);
}

fn hit_test(hitboxes: &[HitRect], x: i32, y: i32) -> Option<usize> {
    for (i, hb) in hitboxes.iter().enumerate().rev() {
        if x >= hb.rect.left && x < hb.rect.right && y >= hb.rect.top && y < hb.rect.bottom {
            return Some(i);
        }
    }
    None
}

struct TabSnap {
    title: String,
    is_active: bool,
}

struct PaneSnap {
    loc: Location,
    sort_field: SortField,
    sort_order: SortOrder,
    group_by: GroupBy,
    view_mode: ViewMode,
    entries: Vec<FileEntry>,
    filtered_indices: Vec<usize>,
    display_rows: Vec<DisplayRow>,
    selected: HashSet<usize>,
    scroll_y: i32,
    error_banner: Option<String>,
}

impl PaneSnap {
    fn empty() -> Self {
        Self {
            loc: Location::ThisPc,
            sort_field: SortField::Name,
            sort_order: SortOrder::Asc,
            group_by: GroupBy::None,
            view_mode: ViewMode::Details,
            entries: Vec::new(),
            filtered_indices: Vec::new(),
            display_rows: Vec::new(),
            selected: HashSet::new(),
            scroll_y: 0,
            error_banner: None,
        }
    }
}

struct PaintSnapshot {
    icons: Arc<AsyncIconStore>,
    tabs: Vec<TabSnap>,
    can_back: bool,
    can_forward: bool,
    can_up: bool,
    loc: Location,
    address_text: String,
    filter_text: String,
    active_view_mode: ViewMode,
    active_group_by: GroupBy,
    dual_pane: bool,
    active_pane: usize,
    split_ratio: f32,
    panes: [PaneSnap; 2],
    can_undo: bool,
    selected_count: usize,
    selected_archive_count: usize,
    marquee: Option<(usize, i32, i32, i32, i32)>,
    restore_session: bool,
    focus: TextFocus,
    edit_buf: String,
    rename_target_path: Option<String>,
    show_hidden: bool,
    drives: Vec<DriveInfo>,
    quick_dirs: Vec<(String, String)>,
    wsl_distros: Vec<String>,
    sidebar_dragging_idx: Option<usize>,
    sidebar_drag_insert_idx: Option<usize>,
    sidebar_rename_idx: Option<usize>,
    sidebar_scroll_y: i32,
    preview: PreviewOverlayState,
    status_note: Option<String>,
    prev_hover: Option<usize>,
    drop_hover: Option<usize>,
    drop_hover_pane_bg: Option<usize>,
    theme_preset: ThemePreset,
    palette: ExplorerPalette,
    theme_picker_open: bool,
    theme_picker_scroll: i32,
    zoom_scale: f32,
}

fn draw_icon_d2d(r: &mut D2dRenderer, icon_data: Option<(String, Arc<IconPixels>)>, dest: RectF) {
    if let Some((key, pixels)) = icon_data {
        if let Some(bmp) = r.get_or_upload_icon(&key, &pixels) {
            r.draw_bitmap(&bmp, dest, 1.0);
        }
    }
}

fn draw_thumb_fit_d2d(r: &mut D2dRenderer, icon_data: Option<(String, Arc<IconPixels>)>, bounds: RectF) {
    if let Some((key, pixels)) = icon_data {
        if let Some(bmp) = r.get_or_upload_icon(&key, &pixels) {
            r.draw_bitmap_fit(&bmp, bounds, 1.0);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_pane(
    r: &mut D2dRenderer,
    pal: &ExplorerPalette,
    snap: &PaintSnapshot,
    pane_idx: usize,
    pane_snap: &PaneSnap,
    pane_rect: RectF,
    is_active_pane: bool,
    show_pane_header: bool,
    scale: f32,
    new_hitboxes: &mut Vec<HitRect>,
) -> (PaneLayoutInfo, i32) {
    let col_content_top = to_color_f(pal.content_top);
    let col_content_bot = to_color_f(pal.content_bot);
    let col_card_top = to_color_f(pal.card_top);
    let col_card_bot = to_color_f(pal.card_bot);
    let col_input_bg = to_color_f(pal.input_bg);
    let col_hover = to_color_f(pal.hover);
    let col_selected_top = to_color_f(pal.selected_top);
    let col_selected_bot = to_color_f(pal.selected_bot);
    let col_drop_fill = to_color_f(pal.drop_fill);
    let col_hairline = to_color_f(pal.hairline);
    let col_text = to_color_f(pal.text);
    let col_muted = to_color_f(pal.muted);
    let col_accent = to_color_f(pal.accent);
    let col_accent_deep = to_color_f(pal.accent_deep);
    let col_warn = to_color_f(pal.warn);
    let col_bar_track = to_color_f(pal.bar_track);
    let col_scrollbar = to_color_f(pal.scrollbar);
    let col_sheen_top = to_color_f(pal.sheen_top);
    let col_rim_top = to_color_f(pal.rim_top);
    let col_rim_mid = to_color_f(pal.rim_mid);
    let col_rim_bot = to_color_f(pal.rim_bot);

    // Floating inset Liquid Glass squircle container for the content pane
    r.draw_liquid_glass_panel(
        pane_rect,
        pxf(14.0, scale),
        col_content_top,
        col_content_bot,
        col_sheen_top,
        if is_active_pane && show_pane_header { col_accent.with_alpha(0.70) } else { col_rim_top },
        col_rim_mid,
        col_rim_bot,
    );

    let mut layout = PaneLayoutInfo {
        bounds: pane_rect.to_rect(),
        view_mode: pane_snap.view_mode,
        row_h: row_height_px(scale, snap.zoom_scale),
        ..PaneLayoutInfo::default()
    };
    let mut clamped_scroll = pane_snap.scroll_y;
    let mut content_top = pane_rect.y + pxf(4.0, scale);
    let pane_bottom = (pane_rect.y + pane_rect.h - pxf(6.0, scale)).max(content_top + 1.0);

    if show_pane_header {
        let hdr_h = pxf(PANE_HDR_H, scale);
        let hdr_rc = RectF::new(
            pane_rect.x + pxf(8.0, scale),
            pane_rect.y + pxf(6.0, scale),
            (pane_rect.w - pxf(16.0, scale)).max(20.0),
            hdr_h - pxf(2.0, scale),
        );
        if is_active_pane {
            r.draw_liquid_glass_panel(
                hdr_rc,
                pxf(9.0, scale),
                col_selected_top,
                col_selected_bot,
                col_sheen_top,
                col_rim_top,
                col_rim_mid,
                col_rim_bot,
            );
        } else {
            r.fill_rounded_gradient_v(hdr_rc, pxf(9.0, scale), col_card_top, col_card_bot);
            r.stroke_rounded_rect(hdr_rc.inset(0.5, 0.5), pxf(8.5, scale), col_hairline, 1.0);
        }
        let pane_tag = if pane_idx == 0 { "Left" } else { "Right" };
        let title = format!("{pane_tag}: {}", pane_snap.loc.address_text());
        r.draw_text(
            &title,
            RectF::new(hdr_rc.x + pxf(10.0, scale), hdr_rc.y, (hdr_rc.w - pxf(20.0, scale)).max(10.0), hdr_rc.h),
            pxf(11.5, scale),
            if is_active_pane { FontKind::SemiBold } else { FontKind::Regular },
            Align::Left,
            if is_active_pane { col_text } else { col_muted },
            true,
        );
        new_hitboxes.push(HitRect {
            rect: hdr_rc.to_rect(),
            action: HitAction::PaneFocus(pane_idx),
        });
        content_top = hdr_rc.y + hdr_rc.h + pxf(4.0, scale);
    }

    let pane_left = pane_rect.x + pxf(4.0, scale);
    let pane_right = pane_rect.x + pane_rect.w - pxf(SCROLLBAR_W, scale) - pxf(6.0, scale);
    let icon18 = pxf(18.0, scale);
    let col_hdr_h = pxf(COL_HEADER_H, scale);
    let row_h = row_height_px(scale, snap.zoom_scale);
    let list_icon = pxf(16.0 * snap.zoom_scale, scale);
    let list_icon_lookup = if snap.zoom_scale >= 1.35 { 32 } else { 16 };

    if pane_snap.loc == Location::ThisPc {
        layout.content_view_h = (pane_bottom - content_top).max(1.0) as i32;
        r.push_clip(RectF::new(pane_left, content_top, (pane_rect.w - pxf(8.0, scale)).max(1.0), (pane_bottom - content_top).max(1.0)));
        let pad_x = pxf(18.0, scale);
        let mut cy = content_top + pxf(14.0, scale);
        r.draw_text(
            "Devices and drives",
            RectF::new(pane_left + pad_x, cy, (pane_right - pane_left - pad_x).max(40.0), pxf(24.0, scale)),
            pxf(14.0, scale),
            FontKind::SemiBold,
            Align::Left,
            col_text,
            false,
        );
        cy += pxf(32.0, scale);

        let card_w = pxf(248.0, scale).min((pane_right - pane_left - pad_x * 2.0).max(160.0));
        let card_h = pxf(76.0, scale);
        let gap = pxf(12.0, scale);
        let mut cx_card = pane_left + pad_x;
        for (i, drv) in snap.drives.iter().enumerate() {
            if cx_card + card_w > pane_right && cx_card > pane_left + pad_x {
                cx_card = pane_left + pad_x;
                cy += card_h + gap;
            }
            let crc = RectF::new(cx_card, cy, card_w, card_h);
            let hb_idx = new_hitboxes.len();
            let is_drop = snap.drop_hover == Some(hb_idx);
            let is_hov = snap.prev_hover == Some(hb_idx);
            let (top_c, bot_c, r_top) = if is_drop {
                (col_drop_fill, col_selected_bot, col_accent)
            } else if is_hov {
                (col_hover, col_card_bot, col_rim_top)
            } else {
                (col_card_top, col_card_bot, col_rim_top)
            };
            r.draw_liquid_glass_panel(
                crc,
                pxf(12.0, scale),
                top_c,
                bot_c,
                col_sheen_top,
                r_top,
                col_rim_mid,
                col_rim_bot,
            );
            new_hitboxes.push(HitRect {
                rect: crc.to_rect(),
                action: HitAction::DriveCard(pane_idx, i),
            });

            let i34 = pxf(34.0, scale);
            draw_icon_d2d(
                r,
                snap.icons.get_or_queue_drive(&drv.root, 32),
                RectF::new(crc.x + pxf(14.0, scale), crc.y + (card_h - i34) * 0.5, i34, i34),
            );
            let tx_left = crc.x + pxf(58.0, scale);
            r.draw_text(
                &drv.label,
                RectF::new(tx_left, crc.y + pxf(11.0, scale), crc.w - pxf(68.0, scale), pxf(20.0, scale)),
                pxf(13.0, scale),
                FontKind::Medium,
                Align::Left,
                col_text,
                true,
            );
            let bar_rc = RectF::new(tx_left, crc.y + pxf(36.0, scale), crc.w - pxf(72.0, scale), pxf(7.0, scale));
            r.fill_rounded_rect(bar_rc, pxf(3.5, scale), col_bar_track);
            if drv.total_bytes > 0 {
                let used = drv.total_bytes.saturating_sub(drv.free_bytes);
                let frac = (used as f32 / drv.total_bytes as f32).clamp(0.0, 1.0);
                let fill_w = (bar_rc.w * frac).max(pxf(6.0, scale));
                if frac > 0.90 {
                    r.fill_rounded_rect(RectF::new(bar_rc.x, bar_rc.y, fill_w, bar_rc.h), pxf(3.5, scale), col_warn);
                } else {
                    r.fill_rounded_gradient_h(
                        RectF::new(bar_rc.x, bar_rc.y, fill_w, bar_rc.h),
                        pxf(3.5, scale),
                        col_accent_deep,
                        col_accent,
                    );
                }
            }
            let cap_txt = format!(
                "{} free of {}",
                format_drive_gb(drv.free_bytes),
                format_drive_gb(drv.total_bytes)
            );
            r.draw_text(
                &cap_txt,
                RectF::new(tx_left, crc.y + pxf(48.0, scale), crc.w - pxf(68.0, scale), pxf(18.0, scale)),
                pxf(11.0, scale),
                FontKind::Regular,
                Align::Left,
                col_muted,
                true,
            );
            cx_card += card_w + gap;
        }

        cy += card_h + pxf(28.0, scale);
        r.draw_text(
            "Quick access",
            RectF::new(pane_left + pad_x, cy, (pane_right - pane_left - pad_x).max(40.0), pxf(24.0, scale)),
            pxf(14.0, scale),
            FontKind::SemiBold,
            Align::Left,
            col_text,
            false,
        );
        cy += pxf(30.0, scale);
        cx_card = pane_left + pad_x;
        let q_w = pxf(156.0, scale);
        let q_h = pxf(44.0, scale);
        for (i, (qname, qpath)) in snap.quick_dirs.iter().enumerate() {
            if cx_card + q_w > pane_right && cx_card > pane_left + pad_x {
                cx_card = pane_left + pad_x;
                cy += q_h + pxf(10.0, scale);
            }
            let qrc = RectF::new(cx_card, cy, q_w, q_h);
            let hb_idx = new_hitboxes.len();
            let is_drop = snap.drop_hover == Some(hb_idx);
            let is_hov = snap.prev_hover == Some(hb_idx);
            let (top_c, bot_c, r_top) = if is_drop {
                (col_drop_fill, col_selected_bot, col_accent)
            } else if is_hov {
                (col_hover, col_card_bot, col_rim_top)
            } else {
                (col_card_top, col_card_bot, col_rim_top)
            };
            r.draw_liquid_glass_panel(
                qrc,
                pxf(10.0, scale),
                top_c,
                bot_c,
                col_sheen_top,
                r_top,
                col_rim_mid,
                col_rim_bot,
            );
            draw_icon_d2d(
                r,
                snap.icons.get_or_queue_path(qpath, 18),
                RectF::new(qrc.x + pxf(12.0, scale), qrc.y + (q_h - icon18) * 0.5, icon18, icon18),
            );
            r.draw_text(
                qname,
                RectF::new(qrc.x + pxf(38.0, scale), qrc.y, qrc.w - pxf(46.0, scale), qrc.h),
                pxf(12.5, scale),
                FontKind::Medium,
                Align::Left,
                col_text,
                true,
            );
            new_hitboxes.push(HitRect {
                rect: qrc.to_rect(),
                action: HitAction::QuickCard(pane_idx, i),
            });
            cx_card += q_w + pxf(10.0, scale);
        }
        r.pop_clip();
    } else if pane_snap.view_mode == ViewMode::Details {
        let col_w = (pane_right - pane_left).max(180.0);
        let compact = col_w < pxf(460.0, scale);
        let w_size = pxf(78.0, scale);
        let w_type = if compact { 0.0 } else { pxf(142.0, scale) };
        let w_date = if compact { pxf(118.0, scale) } else { pxf(136.0, scale) };
        let w_name = (col_w - w_size - w_type - w_date).max(90.0);

        let x_name = pane_left + pxf(10.0, scale);
        let x_date = pane_left + w_name;
        let x_type = x_date + w_date;
        let x_size = x_type + w_type;

        let hdr_strip = RectF::new(
            pane_rect.x + pxf(8.0, scale),
            content_top + pxf(2.0, scale),
            (pane_rect.w - pxf(16.0, scale)).max(20.0),
            col_hdr_h - pxf(4.0, scale),
        );
        r.fill_rounded_gradient_v(hdr_strip, pxf(8.0, scale), col_card_top, col_card_bot);
        r.stroke_rounded_rect(hdr_strip.inset(0.5, 0.5), pxf(7.5, scale), col_hairline, 1.0);

        let mut cols = vec![
            ("Name", SortField::Name, x_name, x_date),
            ("Date modified", SortField::Modified, x_date, x_type),
        ];
        if !compact {
            cols.push(("Type", SortField::Type, x_type, x_size));
        }
        cols.push(("Size", SortField::Size, x_size, pane_right));

        for (title, field, l, right_x) in cols {
            let crc = RectF::new(l, content_top, (right_x - l).max(20.0), col_hdr_h);
            let label = if pane_snap.sort_field == field {
                let arrow = if pane_snap.sort_order == SortOrder::Asc { "\u{25B4}" } else { "\u{25BE}" };
                format!("{title} {arrow}")
            } else {
                title.to_string()
            };
            r.draw_text(
                &label,
                RectF::new(crc.x + pxf(6.0, scale), crc.y, crc.w - pxf(12.0, scale), crc.h),
                pxf(11.5, scale),
                FontKind::Medium,
                if field == SortField::Size { Align::Right } else { Align::Left },
                if pane_snap.sort_field == field { col_text } else { col_muted },
                true,
            );
            new_hitboxes.push(HitRect {
                rect: crc.to_rect(),
                action: HitAction::ColumnSort(pane_idx, field),
            });
        }

        let list_top = content_top + col_hdr_h + pxf(2.0, scale);
        let list_h = (pane_bottom - list_top).max(1.0);
        layout.list_bounds = RectF::new(pane_left, list_top, (pane_right - pane_left).max(1.0), list_h).to_rect();
        layout.name_col_right = x_date.round() as i32;
        layout.content_total_h = (pane_snap.display_rows.len() as i32) * row_h;
        layout.content_view_h = list_h as i32;
        let max_scroll = (layout.content_total_h - layout.content_view_h).max(0);
        if clamped_scroll > max_scroll {
            clamped_scroll = max_scroll;
        }

        if let Some(err) = pane_snap.error_banner.as_deref() {
            r.draw_text(
                err,
                RectF::new(pane_left + pxf(16.0, scale), list_top + pxf(20.0, scale), pane_right - pane_left, pxf(28.0, scale)),
                pxf(13.0, scale),
                FontKind::Medium,
                Align::Left,
                col_warn,
                true,
            );
        } else {
            r.push_clip(RectF::new(pane_left, list_top, (pane_right - pane_left).max(1.0), list_h));
            let first_vis = (clamped_scroll / row_h).max(0) as usize;
            let visible_count = ((layout.content_view_h / row_h) + 2) as usize;
            let end_vis = (first_vis + visible_count).min(pane_snap.display_rows.len());
            let group_indent = if pane_snap.group_by != GroupBy::None {
                pxf(12.0, scale)
            } else {
                0.0
            };

            for vis_idx in first_vis..end_vis {
                let y = list_top + (vis_idx as f32) * (row_h as f32) - clamped_scroll as f32;
                let rrc = RectF::new(
                    pane_left + pxf(4.0, scale),
                    y + pxf(1.0, scale),
                    (pane_right - pane_left - pxf(6.0, scale)).max(20.0),
                    row_h as f32 - pxf(2.0, scale),
                );
                let hb_idx = new_hitboxes.len();

                match &pane_snap.display_rows[vis_idx] {
                    DisplayRow::GroupHeader { key, label, collapsed, .. } => {
                        if snap.prev_hover == Some(hb_idx) {
                            r.fill_rounded_rect(rrc, pxf(8.0, scale), col_hover);
                        }
                        let chev = if *collapsed { "\u{E76C}" } else { "\u{E70D}" };
                        r.draw_text(
                            chev,
                            RectF::new(x_name, y, pxf(16.0, scale), row_h as f32),
                            pxf(10.0, scale),
                            FontKind::Glyph,
                            Align::Center,
                            col_muted,
                            false,
                        );
                        let lbl_font = pxf(12.5 * snap.zoom_scale, scale);
                        let lbl_x = x_name + pxf(22.0, scale);
                        let lbl_w = r.measure_text_width(label, lbl_font, FontKind::Medium);
                        r.draw_text(
                            label,
                            RectF::new(lbl_x, y, (pane_right - lbl_x - pxf(16.0, scale)).max(40.0), row_h as f32),
                            lbl_font,
                            FontKind::Medium,
                            Align::Left,
                            col_text,
                            true,
                        );
                        let line_x1 = lbl_x + lbl_w + pxf(12.0, scale);
                        let line_x2 = pane_right - pxf(10.0, scale);
                        if line_x2 > line_x1 + pxf(8.0, scale) {
                            let line_y = y + (row_h as f32) * 0.5;
                            r.draw_line(line_x1, line_y, line_x2, line_y, col_hairline, 1.0);
                        }
                        new_hitboxes.push(HitRect {
                            rect: rrc.to_rect(),
                            action: HitAction::GroupToggle(pane_idx, key.clone()),
                        });
                    }
                    DisplayRow::Item { filtered_row } => {
                        let row = *filtered_row;
                        let ei = pane_snap.filtered_indices[row];
                        let entry = &pane_snap.entries[ei];
                        let is_drop = snap.drop_hover == Some(hb_idx);
                        let is_sel = pane_snap.selected.contains(&row);
                        let is_renaming = is_active_pane
                            && snap.focus == TextFocus::InlineRename
                            && snap.rename_target_path.as_deref() == Some(entry.path.as_str());

                        if is_drop {
                            r.draw_liquid_glass_panel(
                                rrc,
                                pxf(8.0, scale),
                                col_drop_fill,
                                col_selected_bot,
                                col_sheen_top,
                                col_accent,
                                col_rim_mid,
                                col_rim_bot,
                            );
                        } else if is_sel {
                            r.draw_liquid_glass_panel(
                                rrc,
                                pxf(8.0, scale),
                                col_selected_top,
                                col_selected_bot,
                                col_sheen_top,
                                col_rim_mid,
                                col_rim_bot,
                                col_rim_bot,
                            );
                            if is_active_pane {
                                r.fill_rounded_rect(
                                    RectF::new(rrc.x + pxf(3.0, scale), rrc.y + pxf(6.0, scale), pxf(3.0, scale), rrc.h - pxf(12.0, scale)),
                                    1.5,
                                    col_accent,
                                );
                            }
                        } else if snap.prev_hover == Some(hb_idx) {
                            r.fill_rounded_rect(rrc, pxf(8.0, scale), col_hover);
                        }

                        draw_icon_d2d(
                            r,
                            snap.icons.get_or_queue_entry(entry, list_icon_lookup),
                            RectF::new(
                                x_name + group_indent + pxf(4.0, scale),
                                y + (row_h as f32 - list_icon) * 0.5,
                                list_icon,
                                list_icon,
                            ),
                        );

                        let name_left = x_name + group_indent + list_icon + pxf(12.0, scale);
                        let name_rc = RectF::new(
                            name_left,
                            y,
                            (x_date - pxf(10.0, scale) - name_left).max(40.0),
                            row_h as f32,
                        );
                        let name_font = pxf(12.5 * snap.zoom_scale, scale);
                        let meta_font = pxf(12.0 * snap.zoom_scale, scale);
                        if is_renaming {
                            r.fill_rounded_rect(name_rc, pxf(7.0, scale), col_input_bg);
                            r.stroke_rounded_rect(name_rc, pxf(7.0, scale), col_accent, 1.2);
                            let disp = format!("{}|", snap.edit_buf);
                            r.draw_text(&disp, name_rc, name_font, FontKind::Regular, Align::Left, col_text, true);
                        } else {
                            r.draw_text(&entry.name, name_rc, name_font, FontKind::Regular, Align::Left, col_text, true);
                        }

                        r.draw_text(
                            &entry.modified_str,
                            RectF::new(x_date + pxf(6.0, scale), y, w_date - pxf(12.0, scale), row_h as f32),
                            meta_font,
                            FontKind::Regular,
                            Align::Left,
                            col_muted,
                            true,
                        );
                        if !compact {
                            r.draw_text(
                                &entry.type_label,
                                RectF::new(x_type + pxf(6.0, scale), y, w_type - pxf(12.0, scale), row_h as f32),
                                meta_font,
                                FontKind::Regular,
                                Align::Left,
                                col_muted,
                                true,
                            );
                        }
                        if !entry.is_dir {
                            let sz_s = format_size(entry.size);
                            r.draw_text(
                                &sz_s,
                                RectF::new(x_size, y, (pane_right - x_size - pxf(10.0, scale)).max(20.0), row_h as f32),
                                meta_font,
                                FontKind::Regular,
                                Align::Right,
                                col_muted,
                                false,
                            );
                        }

                        new_hitboxes.push(HitRect {
                            rect: rrc.to_rect(),
                            action: HitAction::ListRow(pane_idx, row),
                        });
                    }
                }
            }
            if let Some((mpane, ax, ay, cx_m, cy_m)) = snap.marquee {
                if mpane == pane_idx {
                    let sy1 = list_top + (ay - clamped_scroll) as f32;
                    let sy2 = list_top + (cy_m - clamped_scroll) as f32;
                    let lx = (ax.min(cx_m)) as f32;
                    let rx = (ax.max(cx_m)) as f32;
                    let ty = sy1.min(sy2);
                    let by = sy1.max(sy2);
                    let mrc = RectF::new(lx, ty, (rx - lx).max(1.0), (by - ty).max(1.0));
                    r.fill_rounded_rect(mrc, pxf(4.0, scale), col_accent.with_alpha(0.22));
                    r.stroke_rounded_rect(mrc.inset(0.5, 0.5), pxf(4.0, scale), col_accent.with_alpha(0.88), 1.25);
                }
            }
            r.pop_clip();

            if layout.content_total_h > layout.content_view_h {
                let track = RectF::new(
                    pane_rect.x + pane_rect.w - pxf(SCROLLBAR_W, scale) - pxf(4.0, scale),
                    list_top + pxf(4.0, scale),
                    pxf(SCROLLBAR_W, scale),
                    list_h - pxf(8.0, scale),
                );
                layout.scroll_track_rect = track.to_rect();
                new_hitboxes.push(HitRect {
                    rect: layout.scroll_track_rect,
                    action: HitAction::ScrollbarTrack(pane_idx),
                });
                let thumb_h = ((list_h / layout.content_total_h as f32) * track.h).max(pxf(30.0, scale));
                let frac = clamped_scroll as f32 / max_scroll.max(1) as f32;
                let thumb_top = track.y + (track.h - thumb_h) * frac;
                r.fill_rounded_rect(
                    RectF::new(track.x + pxf(2.5, scale), thumb_top, pxf(5.0, scale), thumb_h),
                    2.5,
                    col_scrollbar,
                );
            }
        }
    } else {
        // Thumbnail Grid Mode with lazy viewport-only IShellItemImageFactory thumbnail extraction
        let list_top = content_top;
        let list_h = (pane_bottom - list_top).max(1.0);
        let pad = pxf(10.0, scale);
        let tile_zoom = snap.zoom_scale.clamp(0.8, 1.5);
        let tile_w = pxf(THUMB_TILE_W * tile_zoom, scale);
        let tile_h = pxf(THUMB_TILE_H * tile_zoom, scale);
        let gap = pxf(THUMB_GAP, scale);
        let avail_w = (pane_right - pane_left - pad * 2.0).max(tile_w);
        let cols = ((avail_w + gap) / (tile_w + gap)).floor().max(1.0) as usize;
        layout.grid_cols = cols;
        layout.list_bounds = RectF::new(pane_left, list_top, (pane_right - pane_left).max(1.0), list_h).to_rect();
        layout.grid_pad = pad.round() as i32;
        layout.grid_tile_w = tile_w.round() as i32;
        layout.grid_tile_h = tile_h.round() as i32;
        layout.grid_gap = gap.round() as i32;

        let total_items = pane_snap.filtered_indices.len();
        let total_grid_rows = (total_items + cols - 1) / cols;
        let row_step = (tile_h + gap).round() as i32;
        layout.content_total_h = (total_grid_rows as i32) * row_step + (pad as i32) * 2;
        layout.content_view_h = list_h as i32;
        let max_scroll = (layout.content_total_h - layout.content_view_h).max(0);
        if clamped_scroll > max_scroll {
            clamped_scroll = max_scroll;
        }

        if let Some(err) = pane_snap.error_banner.as_deref() {
            r.draw_text(
                err,
                RectF::new(pane_left + pxf(16.0, scale), list_top + pxf(20.0, scale), pane_right - pane_left, pxf(28.0, scale)),
                pxf(13.0, scale),
                FontKind::Medium,
                Align::Left,
                col_warn,
                true,
            );
        } else {
            r.push_clip(RectF::new(pane_left, list_top, (pane_right - pane_left).max(1.0), list_h));
            let first_grid_row = ((clamped_scroll - pad as i32).max(0) / row_step.max(1)) as usize;
            let visible_grid_rows = ((layout.content_view_h / row_step.max(1)) + 2) as usize;
            let end_grid_row = (first_grid_row + visible_grid_rows).min(total_grid_rows);
            let thumb_px = px(96, scale).clamp(64, 192);

            for grid_row in first_grid_row..end_grid_row {
                for col in 0..cols {
                    let row = grid_row * cols + col;
                    if row >= total_items {
                        break;
                    }
                    let ei = pane_snap.filtered_indices[row];
                    let entry = &pane_snap.entries[ei];
                    let tx = pane_left + pad + (col as f32) * (tile_w + gap);
                    let ty = list_top + pad + (grid_row as f32) * (row_step as f32) - clamped_scroll as f32;
                    let trc = RectF::new(tx, ty, tile_w, tile_h);

                    let hb_idx = new_hitboxes.len();
                    let is_drop = snap.drop_hover == Some(hb_idx);
                    let is_sel = pane_snap.selected.contains(&row);
                    let is_renaming = is_active_pane
                        && snap.focus == TextFocus::InlineRename
                        && snap.rename_target_path.as_deref() == Some(entry.path.as_str());

                    let (top_c, bot_c, r_top, r_mid) = if is_drop {
                        (col_drop_fill, col_selected_bot, col_accent, col_accent.with_alpha(0.5))
                    } else if is_sel {
                        (col_selected_top, col_selected_bot, col_accent, col_rim_mid)
                    } else if snap.prev_hover == Some(hb_idx) {
                        (col_hover, col_card_bot, col_rim_top, col_rim_mid)
                    } else {
                        (col_card_top, col_card_bot, col_rim_top, col_rim_mid)
                    };
                    r.draw_liquid_glass_panel(
                        trc,
                        pxf(12.0, scale),
                        top_c,
                        bot_c,
                        col_sheen_top,
                        r_top,
                        r_mid,
                        col_rim_bot,
                    );

                    let thumb_pad = pxf(14.0 * tile_zoom, scale);
                    let thumb_box = RectF::new(
                        trc.x + thumb_pad,
                        trc.y + pxf(10.0 * tile_zoom, scale),
                        (trc.w - thumb_pad * 2.0).max(20.0),
                        pxf(92.0 * tile_zoom, scale),
                    );
                    draw_thumb_fit_d2d(r, snap.icons.get_or_queue_thumbnail(entry, thumb_px), thumb_box);

                    let lbl_rc = RectF::new(
                        trc.x + pxf(6.0, scale),
                        trc.y + pxf(108.0 * tile_zoom, scale),
                        (trc.w - pxf(12.0, scale)).max(20.0),
                        pxf(28.0 * tile_zoom, scale),
                    );
                    let lbl_font = pxf(11.5 * tile_zoom.min(1.25), scale);
                    if is_renaming {
                        r.fill_rounded_rect(lbl_rc, pxf(7.0, scale), col_input_bg);
                        r.stroke_rounded_rect(lbl_rc, pxf(7.0, scale), col_accent, 1.2);
                        let disp = format!("{}|", snap.edit_buf);
                        r.draw_text(&disp, lbl_rc, lbl_font, FontKind::Regular, Align::Center, col_text, true);
                    } else {
                        r.draw_text(&entry.name, lbl_rc, lbl_font, FontKind::Regular, Align::Center, col_text, true);
                    }

                    new_hitboxes.push(HitRect {
                        rect: trc.to_rect(),
                        action: HitAction::ListRow(pane_idx, row),
                    });
                }
            }
            if let Some((mpane, ax, ay, cx_m, cy_m)) = snap.marquee {
                if mpane == pane_idx {
                    let sy1 = list_top + (ay - clamped_scroll) as f32;
                    let sy2 = list_top + (cy_m - clamped_scroll) as f32;
                    let lx = (ax.min(cx_m)) as f32;
                    let rx = (ax.max(cx_m)) as f32;
                    let ty = sy1.min(sy2);
                    let by = sy1.max(sy2);
                    let mrc = RectF::new(lx, ty, (rx - lx).max(1.0), (by - ty).max(1.0));
                    r.fill_rounded_rect(mrc, pxf(4.0, scale), col_accent.with_alpha(0.22));
                    r.stroke_rounded_rect(mrc.inset(0.5, 0.5), pxf(4.0, scale), col_accent.with_alpha(0.88), 1.25);
                }
            }
            r.pop_clip();

            if layout.content_total_h > layout.content_view_h {
                let track = RectF::new(
                    pane_rect.x + pane_rect.w - pxf(SCROLLBAR_W, scale) - pxf(4.0, scale),
                    list_top + pxf(4.0, scale),
                    pxf(SCROLLBAR_W, scale),
                    list_h - pxf(8.0, scale),
                );
                layout.scroll_track_rect = track.to_rect();
                new_hitboxes.push(HitRect {
                    rect: layout.scroll_track_rect,
                    action: HitAction::ScrollbarTrack(pane_idx),
                });
                let thumb_h = ((list_h / layout.content_total_h as f32) * track.h).max(pxf(30.0, scale));
                let frac = clamped_scroll as f32 / max_scroll.max(1) as f32;
                let thumb_top = track.y + (track.h - thumb_h) * frac;
                r.fill_rounded_rect(
                    RectF::new(track.x + pxf(2.5, scale), thumb_top, pxf(5.0, scale), thumb_h),
                    2.5,
                    col_scrollbar,
                );
            }
        }
    }

    if snap.drop_hover_pane_bg == Some(pane_idx) {
        r.stroke_rounded_rect(
            pane_rect.inset(1.0, 1.0),
            pxf(13.0, scale),
            col_accent,
            2.0,
        );
    }

    (layout, clamped_scroll)
}

fn paint_preview_overlay(
    r: &mut D2dRenderer,
    pal: &ExplorerPalette,
    snap: &PaintSnapshot,
    width: f32,
    height: f32,
    scale: f32,
    new_hitboxes: &mut Vec<HitRect>,
) -> i32 {
    let col_backdrop = to_color_f(pal.modal_backdrop);
    let col_modal_top = to_color_f(pal.modal_top);
    let col_modal_bot = to_color_f(pal.modal_bot);
    let col_input_bg = to_color_f(pal.input_bg);
    let col_card_top = to_color_f(pal.card_top);
    let col_card_bot = to_color_f(pal.card_bot);
    let col_hover = to_color_f(pal.hover);
    let col_sheen_top = to_color_f(pal.sheen_top);
    let col_rim_top = to_color_f(pal.rim_top);
    let col_rim_mid = to_color_f(pal.rim_mid);
    let col_rim_bot = to_color_f(pal.rim_bot);
    let col_hairline = to_color_f(pal.hairline);
    let col_text = to_color_f(pal.text);
    let col_muted = to_color_f(pal.muted);

    let mut clamped_scroll = snap.preview.scroll_y.max(0);

    r.fill_rect(RectF::new(0.0, 0.0, width, height), col_backdrop);
    new_hitboxes.push(HitRect {
        rect: RectF::new(0.0, 0.0, width, height).to_rect(),
        action: HitAction::PreviewBackdrop,
    });

    let modal_w = (width * 0.74).clamp(pxf(340.0, scale), pxf(820.0, scale));
    let modal_h = (height * 0.78).clamp(pxf(260.0, scale), pxf(600.0, scale));
    let modal_rc = RectF::new((width - modal_w) * 0.5, (height - modal_h) * 0.5, modal_w, modal_h);

    r.draw_liquid_glass_panel(
        modal_rc,
        pxf(18.0, scale),
        col_modal_top,
        col_modal_bot,
        col_sheen_top,
        col_rim_top,
        col_rim_mid,
        col_rim_bot,
    );
    new_hitboxes.push(HitRect {
        rect: modal_rc.to_rect(),
        action: HitAction::PreviewModal,
    });

    let hdr_h = pxf(46.0, scale);
    let ftr_h = pxf(36.0, scale);
    let close_sz = pxf(26.0, scale);
    let close_rc = RectF::new(
        modal_rc.x + modal_rc.w - close_sz - pxf(12.0, scale),
        modal_rc.y + (hdr_h - close_sz) * 0.5,
        close_sz,
        close_sz,
    );
    let close_hb = new_hitboxes.len();
    let close_hov = snap.prev_hover == Some(close_hb);
    r.draw_liquid_glass_panel(
        close_rc,
        pxf(8.0, scale),
        if close_hov { col_hover } else { col_card_top },
        col_card_bot,
        col_sheen_top,
        col_rim_top,
        col_rim_mid,
        col_rim_bot,
    );
    vectors::draw_close_x(r, close_rc.inset(pxf(6.5, scale), pxf(6.5, scale)), col_text);
    new_hitboxes.push(HitRect {
        rect: close_rc.to_rect(),
        action: HitAction::PreviewBackdrop,
    });

    r.draw_line(
        modal_rc.x + pxf(14.0, scale),
        modal_rc.y + hdr_h,
        modal_rc.x + modal_rc.w - pxf(14.0, scale),
        modal_rc.y + hdr_h,
        col_hairline,
        1.0,
    );
    r.draw_line(
        modal_rc.x + pxf(14.0, scale),
        modal_rc.y + modal_rc.h - ftr_h,
        modal_rc.x + modal_rc.w - pxf(14.0, scale),
        modal_rc.y + modal_rc.h - ftr_h,
        col_hairline,
        1.0,
    );

    let Some(data) = snap.preview.data.as_ref() else {
        r.draw_text(
            "Quick Look",
            RectF::new(modal_rc.x + pxf(18.0, scale), modal_rc.y, modal_rc.w - pxf(64.0, scale), hdr_h),
            pxf(14.0, scale),
            FontKind::SemiBold,
            Align::Left,
            col_text,
            true,
        );
        r.draw_text(
            "Loading preview...",
            RectF::new(modal_rc.x, modal_rc.y + hdr_h, modal_rc.w, modal_rc.h - hdr_h - ftr_h),
            pxf(13.0, scale),
            FontKind::Regular,
            Align::Center,
            col_muted,
            false,
        );
        return 0;
    };

    r.draw_text(
        &data.metadata.name,
        RectF::new(modal_rc.x + pxf(18.0, scale), modal_rc.y, (close_rc.x - modal_rc.x - pxf(200.0, scale)).max(80.0), hdr_h),
        pxf(14.0, scale),
        FontKind::SemiBold,
        Align::Left,
        col_text,
        true,
    );
    let hint = if data.text_truncated {
        "Truncated at 64 KB  •  Space / Esc"
    } else {
        "Space / Esc"
    };
    r.draw_text(
        hint,
        RectF::new(close_rc.x - pxf(190.0, scale), modal_rc.y, pxf(180.0, scale), hdr_h),
        pxf(11.5, scale),
        FontKind::Regular,
        Align::Right,
        col_muted,
        false,
    );

    let body_outer = RectF::new(
        modal_rc.x + pxf(14.0, scale),
        modal_rc.y + hdr_h + pxf(10.0, scale),
        modal_rc.w - pxf(28.0, scale),
        (modal_rc.h - hdr_h - ftr_h - pxf(20.0, scale)).max(40.0),
    );
    r.fill_rounded_rect(body_outer, pxf(12.0, scale), col_input_bg);
    r.stroke_rounded_rect(body_outer.inset(0.5, 0.5), pxf(11.5, scale), col_hairline, 1.0);
    let body_rc = body_outer.inset(pxf(10.0, scale), pxf(8.0, scale));

    match data.kind {
        PreviewKind::Text => {
            if let Some(txt) = data.text.as_deref() {
                let line_h = pxf(16.0, scale).max(12.0);
                let approx_cpl = ((body_rc.w / pxf(7.0, scale)).floor() as usize).max(20);
                let est_lines: usize = txt
                    .lines()
                    .map(|l| 1 + l.chars().count() / approx_cpl)
                    .sum::<usize>()
                    .max(1);
                let est_h = (est_lines as f32 + 2.0) * line_h;
                let max_scroll = (est_h - body_rc.h).max(0.0).round() as i32;
                clamped_scroll = clamped_scroll.min(max_scroll);

                r.push_clip(body_rc);
                let text_rc = RectF::new(
                    body_rc.x,
                    body_rc.y - clamped_scroll as f32,
                    body_rc.w,
                    est_h.max(body_rc.h) + pxf(200.0, scale),
                );
                r.draw_text_multiline(txt, text_rc, pxf(12.0, scale), FontKind::Mono, col_text);
                r.pop_clip();
            }
        }
        PreviewKind::Image => {
            clamped_scroll = 0;
            if let Some(px_arc) = data.image.as_ref() {
                draw_thumb_fit_d2d(r, Some((data.bitmap_key.clone(), Arc::clone(px_arc))), body_rc);
            } else {
                r.draw_text(
                    "Unable to decode image preview",
                    body_rc,
                    pxf(13.0, scale),
                    FontKind::Regular,
                    Align::Center,
                    col_muted,
                    false,
                );
            }
        }
        PreviewKind::Directory | PreviewKind::Binary => {
            clamped_scroll = 0;
            let img_rc = RectF::new(
                body_rc.x,
                body_rc.y,
                body_rc.w,
                (body_rc.h * 0.65).max(80.0),
            );
            if let Some(px_arc) = data.image.as_ref() {
                draw_thumb_fit_d2d(r, Some((data.bitmap_key.clone(), Arc::clone(px_arc))), img_rc);
            }
            let msg = data
                .text
                .as_deref()
                .unwrap_or("Binary or unsupported format — metadata shown below.");
            r.draw_text(
                msg,
                RectF::new(body_rc.x, img_rc.y + img_rc.h + pxf(8.0, scale), body_rc.w, pxf(36.0, scale)),
                pxf(12.5, scale),
                FontKind::Regular,
                Align::Center,
                col_muted,
                true,
            );
        }
    }

    let footer_txt = format!(
        "{}   •   {}   •   {}   •   {}",
        data.metadata.type_label,
        data.metadata.size_str,
        if data.metadata.modified_str.is_empty() { "—" } else { &data.metadata.modified_str },
        data.metadata.path
    );
    r.draw_text(
        &footer_txt,
        RectF::new(
            modal_rc.x + pxf(16.0, scale),
            modal_rc.y + modal_rc.h - ftr_h,
            modal_rc.w - pxf(32.0, scale),
            ftr_h,
        ),
        pxf(11.5, scale),
        FontKind::Regular,
        Align::Left,
        col_muted,
        true,
    );
    clamped_scroll
}

fn rect_intersection(a: RectF, b: RectF) -> Option<RectF> {
    let x1 = a.x.max(b.x);
    let y1 = a.y.max(b.y);
    let x2 = (a.x + a.w).min(b.x + b.w);
    let y2 = (a.y + a.h).min(b.y + b.h);
    if x2 > x1 && y2 > y1 {
        Some(RectF::new(x1, y1, x2 - x1, y2 - y1))
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_theme_overlay(
    r: &mut D2dRenderer,
    pal: &ExplorerPalette,
    snap: &PaintSnapshot,
    width: f32,
    height: f32,
    scale: f32,
    ws_mb: f64,
    priv_mb: f64,
    new_hitboxes: &mut Vec<HitRect>,
) -> i32 {
    let col_backdrop = to_color_f(pal.modal_backdrop);
    let col_modal_top = to_color_f(pal.modal_top);
    let col_modal_bot = to_color_f(pal.modal_bot);
    let col_input_bg = to_color_f(pal.input_bg);
    let col_card_top = to_color_f(pal.card_top);
    let col_card_bot = to_color_f(pal.card_bot);
    let col_selected_top = to_color_f(pal.selected_top);
    let col_selected_bot = to_color_f(pal.selected_bot);
    let col_hover = to_color_f(pal.hover);
    let col_sheen_top = to_color_f(pal.sheen_top);
    let col_rim_top = to_color_f(pal.rim_top);
    let col_rim_mid = to_color_f(pal.rim_mid);
    let col_rim_bot = to_color_f(pal.rim_bot);
    let col_hairline = to_color_f(pal.hairline);
    let col_text = to_color_f(pal.text);
    let col_muted = to_color_f(pal.muted);
    let col_accent = to_color_f(pal.accent);

    r.fill_rect(RectF::new(0.0, 0.0, width, height), col_backdrop);
    new_hitboxes.push(HitRect {
        rect: RectF::new(0.0, 0.0, width, height).to_rect(),
        action: HitAction::ThemeOverlayBackdrop,
    });

    let modal_w = (width * 0.74).clamp(pxf(360.0, scale), pxf(680.0, scale));
    let modal_h = (height * 0.78).clamp(pxf(300.0, scale), pxf(540.0, scale));
    let modal_rc = RectF::new((width - modal_w) * 0.5, (height - modal_h) * 0.5, modal_w, modal_h);

    r.draw_liquid_glass_panel(
        modal_rc,
        pxf(18.0, scale),
        col_modal_top,
        col_modal_bot,
        col_sheen_top,
        col_rim_top,
        col_rim_mid,
        col_rim_bot,
    );
    new_hitboxes.push(HitRect {
        rect: modal_rc.to_rect(),
        action: HitAction::ThemeOverlayModal,
    });

    let hdr_h = pxf(54.0, scale);
    let ftr_h = pxf(30.0, scale);
    let close_sz = pxf(26.0, scale);
    let close_rc = RectF::new(
        modal_rc.x + modal_rc.w - close_sz - pxf(14.0, scale),
        modal_rc.y + (hdr_h - close_sz) * 0.5,
        close_sz,
        close_sz,
    );
    let close_hb = new_hitboxes.len();
    let close_hov = snap.prev_hover == Some(close_hb);
    r.draw_liquid_glass_panel(
        close_rc,
        pxf(8.0, scale),
        if close_hov { col_hover } else { col_card_top },
        col_card_bot,
        col_sheen_top,
        col_rim_top,
        col_rim_mid,
        col_rim_bot,
    );
    vectors::draw_close_x(r, close_rc.inset(pxf(6.5, scale), pxf(6.5, scale)), col_text);
    new_hitboxes.push(HitRect {
        rect: close_rc.to_rect(),
        action: HitAction::ThemeOverlayBackdrop,
    });

    let title_w = (close_rc.x - modal_rc.x - pxf(28.0, scale)).max(120.0);
    r.draw_text(
        "Themes & Appearance",
        RectF::new(modal_rc.x + pxf(18.0, scale), modal_rc.y + pxf(8.0, scale), title_w, pxf(20.0, scale)),
        pxf(14.0, scale),
        FontKind::SemiBold,
        Align::Left,
        col_text,
        true,
    );
    let active_meta = snap.theme_preset.meta();
    let live_ram_sub = format!(
        "Live RAM: {ws_mb:.1} MB WS / {priv_mb:.1} MB Priv  ·  Active: {}",
        active_meta.name
    );
    r.draw_text(
        &live_ram_sub,
        RectF::new(modal_rc.x + pxf(18.0, scale), modal_rc.y + pxf(29.0, scale), title_w, pxf(16.0, scale)),
        pxf(11.0, scale),
        FontKind::Regular,
        Align::Left,
        col_muted,
        true,
    );

    r.draw_line(
        modal_rc.x + pxf(14.0, scale),
        modal_rc.y + hdr_h,
        modal_rc.x + modal_rc.w - pxf(14.0, scale),
        modal_rc.y + hdr_h,
        col_hairline,
        1.0,
    );
    r.draw_line(
        modal_rc.x + pxf(14.0, scale),
        modal_rc.y + modal_rc.h - ftr_h,
        modal_rc.x + modal_rc.w - pxf(14.0, scale),
        modal_rc.y + modal_rc.h - ftr_h,
        col_hairline,
        1.0,
    );

    let body_outer = RectF::new(
        modal_rc.x + pxf(14.0, scale),
        modal_rc.y + hdr_h + pxf(10.0, scale),
        modal_rc.w - pxf(28.0, scale),
        (modal_rc.h - hdr_h - ftr_h - pxf(20.0, scale)).max(60.0),
    );
    r.fill_rounded_rect(body_outer, pxf(12.0, scale), col_input_bg);

    let pad = pxf(10.0, scale);
    let body_rc = body_outer.inset(pad, pad);
    let gap = pxf(10.0, scale);
    let cols = if body_rc.w < pxf(430.0, scale) { 1 } else { 2 };
    let card_w = if cols == 1 {
        body_rc.w
    } else {
        (body_rc.w - gap) * 0.5
    };
    let card_h = pxf(88.0, scale);
    let total_rows = ThemePreset::ALL.len().div_ceil(cols);
    let content_h = (total_rows as f32 * card_h) + ((total_rows.saturating_sub(1)) as f32 * gap);
    let max_scroll = (content_h - body_rc.h).max(0.0).ceil() as i32;
    let clamped_scroll = snap.theme_picker_scroll.clamp(0, max_scroll);

    r.push_clip(body_rc);
    for (idx, &preset) in ThemePreset::ALL.iter().enumerate() {
        let row = idx / cols;
        let col = idx % cols;
        let cx = body_rc.x + col as f32 * (card_w + gap);
        let cy = body_rc.y + row as f32 * (card_h + gap) - clamped_scroll as f32;
        let card_rc = RectF::new(cx, cy, card_w, card_h);
        if card_rc.y + card_rc.h < body_rc.y || card_rc.y > body_rc.y + body_rc.h {
            continue;
        }

        let meta = preset.meta();
        let is_selected = preset == snap.theme_preset;
        let hb_idx = new_hitboxes.len();
        let is_hov = snap.prev_hover == Some(hb_idx);
        let top_col = if is_selected {
            col_selected_top
        } else if is_hov {
            col_hover
        } else {
            col_card_top
        };
        let bot_col = if is_selected { col_selected_bot } else { col_card_bot };

        r.draw_liquid_glass_panel(
            card_rc,
            pxf(11.0, scale),
            top_col,
            bot_col,
            col_sheen_top,
            col_rim_top,
            col_rim_mid,
            col_rim_bot,
        );
        if is_selected {
            r.stroke_rounded_rect(card_rc.inset(0.5, 0.5), pxf(10.5, scale), col_accent, 1.5);
        }

        if let Some(hit_rc) = rect_intersection(card_rc, body_rc) {
            new_hitboxes.push(HitRect {
                rect: hit_rc.to_rect(),
                action: HitAction::ThemeSelect(preset),
            });
        }

        let inner = card_rc.inset(pxf(11.0, scale), pxf(8.0, scale));
        // 3 mini swatches on top-right
        let sw_sz = pxf(12.0, scale);
        let sw_gap = pxf(4.0, scale);
        let swatches = [meta.swatch_bg, meta.swatch_panel, meta.swatch_accent];
        let sw_total_w = swatches.len() as f32 * sw_sz + (swatches.len() - 1) as f32 * sw_gap;
        let sw_start_x = inner.x + inner.w - sw_total_w;
        for (si, rgb) in swatches.iter().enumerate() {
            let sx = sw_start_x + si as f32 * (sw_sz + sw_gap);
            let s_rc = RectF::new(sx, inner.y + pxf(2.0, scale), sw_sz, sw_sz);
            r.fill_rounded_rect(s_rc, pxf(3.5, scale), to_color_f(Rgba::from_rgb(*rgb, 1.0)));
            r.stroke_rounded_rect(s_rc, pxf(3.5, scale), col_hairline, 1.0);
        }

        // Title + optional Active pill
        let active_pill_w = if is_selected { pxf(44.0, scale) } else { 0.0 };
        let title_max_w = (sw_start_x - inner.x - active_pill_w - pxf(10.0, scale)).max(60.0);
        r.draw_text(
            meta.name,
            RectF::new(inner.x, inner.y, title_max_w, pxf(17.0, scale)),
            pxf(12.5, scale),
            FontKind::SemiBold,
            Align::Left,
            col_text,
            true,
        );
        if is_selected {
            let name_w = r
                .measure_text_width(meta.name, pxf(12.5, scale), FontKind::SemiBold)
                .min(title_max_w);
            let pill_rc = RectF::new(
                inner.x + name_w + pxf(6.0, scale),
                inner.y + pxf(1.0, scale),
                pxf(40.0, scale),
                pxf(15.0, scale),
            );
            r.fill_rounded_rect(pill_rc, pxf(7.5, scale), col_accent.with_alpha(0.22));
            r.draw_text(
                "Active",
                pill_rc,
                pxf(9.5, scale),
                FontKind::SemiBold,
                Align::Center,
                col_accent,
                false,
            );
        }

        // Subtitle
        r.draw_text(
            meta.subtitle,
            RectF::new(inner.x, inner.y + pxf(21.0, scale), inner.w, pxf(16.0, scale)),
            pxf(10.5, scale),
            FontKind::Regular,
            Align::Left,
            col_muted,
            true,
        );

        // Bottom tags: Material tier & Estimated RAM
        let tag_y = inner.y + inner.h - pxf(20.0, scale);
        let tag_h = pxf(18.0, scale);
        let mat_w = (r.measure_text_width(meta.material_label, pxf(10.0, scale), FontKind::Medium)
            + pxf(12.0, scale))
        .min(inner.w * 0.42);
        let mat_rc = RectF::new(inner.x, tag_y, mat_w, tag_h);
        r.fill_rounded_rect(mat_rc, pxf(5.0, scale), to_color_f(pal.pill_bg));
        r.draw_text(
            meta.material_label,
            mat_rc,
            pxf(10.0, scale),
            FontKind::Medium,
            Align::Center,
            col_text,
            true,
        );

        let ram_txt = format!("RAM: {} ({})", meta.ram_estimate, meta.ram_tier);
        let ram_x = mat_rc.x + mat_rc.w + pxf(6.0, scale);
        let ram_w = (inner.x + inner.w - ram_x).max(40.0);
        let ram_rc = RectF::new(ram_x, tag_y, ram_w, tag_h);
        r.fill_rounded_rect(ram_rc, pxf(5.0, scale), col_accent.with_alpha(0.12));
        r.draw_text(
            &ram_txt,
            ram_rc.inset(pxf(6.0, scale), 0.0),
            pxf(10.0, scale),
            FontKind::Medium,
            Align::Left,
            col_accent,
            true,
        );
    }
    r.pop_clip();

    r.draw_text(
        "Palette colors add ~0 MB; RAM depends on backdrop material (Flat < Mica < Acrylic). Esc to close.",
        RectF::new(
            modal_rc.x + pxf(16.0, scale),
            modal_rc.y + modal_rc.h - ftr_h,
            modal_rc.w - pxf(32.0, scale),
            ftr_h,
        ),
        pxf(11.0, scale),
        FontKind::Regular,
        Align::Left,
        col_muted,
        true,
    );

    clamped_scroll
}

unsafe fn paint_explorer_d2d(hwnd: HWND) {
    let snap = {
        let guard = STATE.lock();
        let Some(state) = guard.as_ref() else {
            return;
        };
        let active_pane = state.active_pane_idx();
        let pane = state.panes.active();
        let tab = pane.tab();
        let tabs: Vec<TabSnap> = pane
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| TabSnap {
                title: t.location.title(),
                is_active: i == pane.active_tab,
            })
            .collect();

        let to_pane_snap = |p: &PaneState| {
            let t = p.tab();
            PaneSnap {
                loc: t.location.clone(),
                sort_field: t.sort_field,
                sort_order: t.sort_order,
                group_by: t.group_by,
                view_mode: t.view_mode,
                entries: t.entries.clone(),
                filtered_indices: t.filtered_indices.clone(),
                display_rows: t.display_rows.clone(),
                selected: t.selected.clone(),
                scroll_y: t.scroll_y,
                error_banner: t.error_banner.clone(),
            }
        };

        PaintSnapshot {
            icons: Arc::clone(&state.icons),
            tabs,
            can_back: !tab.back_stack.is_empty(),
            can_forward: !tab.forward_stack.is_empty(),
            can_up: tab.location != Location::ThisPc,
            loc: tab.location.clone(),
            address_text: tab.location.address_text(),
            filter_text: tab.filter_text.clone(),
            active_view_mode: tab.view_mode,
            active_group_by: tab.group_by,
            dual_pane: state.panes.enabled,
            active_pane,
            split_ratio: state.split_ratio,
            panes: [
                to_pane_snap(&state.panes.panes[0]),
                if state.panes.enabled {
                    to_pane_snap(&state.panes.panes[1])
                } else {
                    PaneSnap::empty()
                },
            ],
            can_undo: !state.undo_stack.is_empty(),
            selected_count: selected_entries(tab).len(),
            selected_archive_count: selected_entries(tab)
                .into_iter()
                .filter(|e| !e.is_dir && is_supported_archive(&e.path))
                .count(),
            marquee: state
                .marquee
                .as_ref()
                .filter(|m| m.active)
                .map(|m| (m.pane, m.anchor_x, m.anchor_content_y, m.curr_x, m.curr_content_y)),
            restore_session: state.restore_session,
            focus: state.focus,
            edit_buf: state.edit_buf.clone(),
            rename_target_path: state.rename_target_path.clone(),
            show_hidden: state.show_hidden,
            drives: state.drives.clone(),
            quick_dirs: state.quick_dirs.clone(),
            wsl_distros: state.wsl_distros.clone(),
            sidebar_dragging_idx: state.sidebar_dragging_idx,
            sidebar_drag_insert_idx: state.sidebar_drag_insert_idx,
            sidebar_rename_idx: state.sidebar_rename_idx,
            sidebar_scroll_y: state.sidebar_scroll_y,
            preview: if state.preview.open {
                state.preview.clone()
            } else {
                PreviewOverlayState::default()
            },
            status_note: state.status_note.clone(),
            prev_hover: state.hover_idx,
            drop_hover: state.drop_hover_hitbox,
            drop_hover_pane_bg: state.drop_hover_pane_bg,
            theme_preset: state.theme_preset,
            palette: state.palette,
            theme_picker_open: state.theme_picker_open,
            theme_picker_scroll: state.theme_picker_scroll,
            zoom_scale: state.zoom_scale,
        }
    };

    let mut client = RECT::default();
    let _ = GetClientRect(hwnd, &mut client);
    let width = (client.right - client.left).max(1) as f32;
    let height = (client.bottom - client.top).max(1) as f32;
    let scale = dpi_scale(hwnd);

    let mut new_hitboxes: Vec<HitRect> = Vec::with_capacity(128);
    let mut new_layouts = [PaneLayoutInfo::default(), PaneLayoutInfo::default()];
    let mut clamped_scrolls = [snap.panes[0].scroll_y, snap.panes[1].scroll_y];
    let mut clamped_preview_scroll = snap.preview.scroll_y;
    let mut clamped_theme_scroll = snap.theme_picker_scroll;
    let mut sb_rect_out = RECT::default();
    let mut sb_content_h_out = 0i32;
    let mut sb_scroll_out = snap.sidebar_scroll_y;
    let mut sb_quick_rects_out: Vec<RECT> = Vec::with_capacity(snap.quick_dirs.len());

    D2D.with(|cell| {
        let mut opt = cell.borrow_mut();
        if opt.is_none() {
            *opt = D2dRenderer::new(hwnd).ok();
        }
        let Some(r) = opt.as_mut() else {
            return;
        };
        if r.begin_draw().is_err() {
            return;
        }
        r.set_use_squircles(snap.theme_preset.use_squircles());

        // Adaptive Liquid Glass + DWM Accent palette
        let pal = snap.palette;
        let col_glass_top = to_color_f(pal.glass_top);
        let col_glass_bot = to_color_f(pal.glass_bot);
        let col_sidebar_top = to_color_f(pal.sidebar_top);
        let col_sidebar_bot = to_color_f(pal.sidebar_bot);
        let col_cmd_bg = to_color_f(pal.cmd_bg);
        let col_tab_active = to_color_f(pal.tab_active);
        let col_card_top = to_color_f(pal.card_top);
        let col_card_bot = to_color_f(pal.card_bot);
        let col_input_bg = to_color_f(pal.input_bg);
        let col_selected_top = to_color_f(pal.selected_top);
        let col_selected_bot = to_color_f(pal.selected_bot);
        let col_sheen_top = to_color_f(pal.sheen_top);
        let col_rim_top = to_color_f(pal.rim_top);
        let col_rim_mid = to_color_f(pal.rim_mid);
        let col_rim_bot = to_color_f(pal.rim_bot);
        let col_hover = to_color_f(pal.hover);
        let col_drop_fill = to_color_f(pal.drop_fill);
        let col_hairline = to_color_f(pal.hairline);
        let col_text = to_color_f(pal.text);
        let col_muted = to_color_f(pal.muted);
        let col_disabled = to_color_f(pal.disabled);
        let col_accent = to_color_f(pal.accent);

        r.clear(ColorF::rgba(0.0, 0.0, 0.0, 0.0));
        r.fill_rounded_gradient_v(RectF::new(0.0, 0.0, width, height), 0.0, col_glass_top, col_glass_bot);

        let tab_h = pxf(TAB_BAR_H, scale);
        let nav_h = pxf(NAV_BAR_H, scale);
        let cmd_h = pxf(CMD_BAR_H, scale);
        let status_h = pxf(STATUS_BAR_H, scale);
        let sidebar_w = pxf(SIDEBAR_W, scale).min(width / 3.0);
        let icon16 = pxf(16.0, scale);
        let icon18 = pxf(18.0, scale);

        // 1. Tab Strip (Floating Liquid Glass Squircle Tabs)
        let mut tx = pxf(10.0, scale);
        let tab_w = pxf(186.0, scale);
        for (i, t) in snap.tabs.iter().enumerate() {
            let rc = RectF::new(
                tx,
                pxf(6.0, scale),
                tab_w.min((width - pxf(56.0, scale) - tx).max(0.0)),
                tab_h - pxf(8.0, scale),
            );
            if rc.w <= pxf(44.0, scale) {
                break;
            }
            let hb_idx = new_hitboxes.len();
            let is_drop = snap.drop_hover == Some(hb_idx);
            if is_drop {
                r.draw_liquid_glass_panel(
                    rc,
                    pxf(10.0, scale),
                    col_drop_fill,
                    col_selected_bot,
                    col_sheen_top,
                    col_accent,
                    col_rim_mid,
                    col_rim_bot,
                );
            } else if t.is_active {
                r.draw_liquid_glass_panel(
                    rc,
                    pxf(10.0, scale),
                    col_tab_active,
                    col_card_bot,
                    col_sheen_top,
                    col_rim_top,
                    col_rim_mid,
                    col_rim_bot,
                );
            } else if snap.prev_hover == Some(hb_idx) {
                r.fill_rounded_rect(rc, pxf(10.0, scale), col_hover);
            }
            new_hitboxes.push(HitRect {
                rect: rc.to_rect(),
                action: HitAction::TabSelect(i),
            });

            draw_icon_d2d(
                r,
                snap.icons.get_or_queue_folder(16),
                RectF::new(rc.x + pxf(10.0, scale), rc.y + (rc.h - icon16) * 0.5, icon16, icon16),
            );

            let close_sz = pxf(18.0, scale);
            let close_rc = RectF::new(
                rc.x + rc.w - close_sz - pxf(7.0, scale),
                rc.y + (rc.h - close_sz) * 0.5,
                close_sz,
                close_sz,
            );
            let c_idx = new_hitboxes.len();
            let close_hov = snap.prev_hover == Some(c_idx);
            if close_hov {
                r.fill_rounded_rect(close_rc, pxf(6.0, scale), col_hover);
            }
            new_hitboxes.push(HitRect {
                rect: close_rc.to_rect(),
                action: HitAction::TabClose(i),
            });

            r.draw_text(
                &t.title,
                RectF::new(
                    rc.x + pxf(32.0, scale),
                    rc.y,
                    (close_rc.x - (rc.x + pxf(34.0, scale))).max(10.0),
                    rc.h,
                ),
                pxf(12.0, scale),
                if t.is_active { FontKind::Medium } else { FontKind::Regular },
                Align::Left,
                if t.is_active { col_text } else { col_muted },
                true,
            );
            vectors::draw_close_x(
                r,
                close_rc.inset(pxf(4.5, scale), pxf(4.5, scale)),
                if close_hov || t.is_active { col_text } else { col_muted },
            );
            tx += rc.w + pxf(6.0, scale);
        }

        let plus_rc = RectF::new(tx + pxf(2.0, scale), pxf(7.0, scale), pxf(26.0, scale), pxf(26.0, scale));
        let p_idx = new_hitboxes.len();
        let plus_hov = snap.prev_hover == Some(p_idx);
        r.draw_liquid_glass_panel(
            plus_rc,
            pxf(8.0, scale),
            if plus_hov { col_hover } else { col_card_top },
            col_card_bot,
            col_sheen_top,
            col_rim_top,
            col_rim_mid,
            col_rim_bot,
        );
        vectors::draw_plus(r, plus_rc.inset(pxf(6.5, scale), pxf(6.5, scale)), col_text);
        new_hitboxes.push(HitRect {
            rect: plus_rc.to_rect(),
            action: HitAction::TabNew,
        });

        // 2. Navigation + Pill Address + Pill Search Bar
        let nav_top = tab_h;
        let btn_sz = pxf(30.0, scale);
        let btn_y = nav_top + (nav_h - btn_sz) * 0.5;
        let mut nx = pxf(10.0, scale);
        for i in 0..4usize {
            let (act, enabled) = match i {
                0 => (HitAction::NavBack, snap.can_back),
                1 => (HitAction::NavForward, snap.can_forward),
                2 => (HitAction::NavUp, snap.can_up),
                _ => (HitAction::NavRefresh, true),
            };
            let rc = RectF::new(nx, btn_y, btn_sz, btn_sz);
            let idx = new_hitboxes.len();
            let hov = enabled && snap.prev_hover == Some(idx);
            if hov {
                r.draw_liquid_glass_panel(
                    rc,
                    pxf(9.0, scale),
                    col_hover,
                    col_card_bot,
                    col_sheen_top,
                    col_rim_top,
                    col_rim_mid,
                    col_rim_bot,
                );
            } else if enabled {
                r.fill_rounded_gradient_v(rc, pxf(9.0, scale), col_card_top, col_card_bot);
                r.stroke_rounded_rect(rc.inset(0.5, 0.5), pxf(8.5, scale), col_rim_mid, 1.0);
            }
            let icon_col = if enabled { col_text } else { col_disabled };
            let icon_rc = rc.inset(pxf(7.0, scale), pxf(7.0, scale));
            match i {
                0 => vectors::draw_chevron_left(r, icon_rc, icon_col),
                1 => vectors::draw_chevron_right(r, icon_rc, icon_col),
                2 => vectors::draw_arrow_up(r, icon_rc, icon_col),
                _ => vectors::draw_refresh(r, icon_rc, icon_col),
            }
            new_hitboxes.push(HitRect {
                rect: rc.to_rect(),
                action: act,
            });
            nx += btn_sz + pxf(5.0, scale);
        }

        let search_w = pxf(236.0, scale).min(width / 4.0);
        let search_rc = RectF::new(width - search_w - pxf(10.0, scale), btn_y, search_w, btn_sz);
        let addr_rc = RectF::new(
            nx + pxf(6.0, scale),
            btn_y,
            (search_rc.x - pxf(10.0, scale) - (nx + pxf(6.0, scale))).max(80.0),
            btn_sz,
        );

        let addr_pill_r = addr_rc.h * 0.5;
        r.draw_liquid_glass_panel(
            addr_rc,
            addr_pill_r,
            col_input_bg,
            col_card_bot,
            col_sheen_top,
            if snap.focus == TextFocus::AddressEdit { col_accent } else { col_rim_top },
            col_rim_mid,
            col_rim_bot,
        );
        if snap.focus == TextFocus::AddressEdit {
            r.stroke_rounded_rect(addr_rc.inset(0.5, 0.5), addr_pill_r - 0.5, col_accent, 1.3);
        }
        new_hitboxes.push(HitRect {
            rect: addr_rc.to_rect(),
            action: HitAction::AddressBox,
        });

        if snap.focus == TextFocus::AddressEdit {
            let disp = format!("{}|", snap.edit_buf);
            r.draw_text(
                &disp,
                RectF::new(addr_rc.x + pxf(14.0, scale), addr_rc.y, addr_rc.w - pxf(28.0, scale), addr_rc.h),
                pxf(12.5, scale),
                FontKind::Regular,
                Align::Left,
                col_text,
                true,
            );
        } else {
            let parts = breadcrumb_parts(&snap.loc);
            let mut bx = addr_rc.x + pxf(10.0, scale);
            for (idx, (label, target)) in parts.iter().enumerate() {
                let tw = r.measure_text_width(label, pxf(12.5, scale), FontKind::Regular);
                let w_est = (tw + pxf(16.0, scale)).min(pxf(180.0, scale));
                if bx + w_est > addr_rc.x + addr_rc.w - pxf(18.0, scale) {
                    break;
                }
                let brc = RectF::new(bx, addr_rc.y + pxf(3.0, scale), w_est, addr_rc.h - pxf(6.0, scale));
                let hb_idx = new_hitboxes.len();
                if snap.drop_hover == Some(hb_idx) {
                    r.fill_rounded_rect(brc, pxf(7.0, scale), col_drop_fill);
                    r.stroke_rounded_rect(brc, pxf(7.0, scale), col_accent, 1.5);
                } else if snap.prev_hover == Some(hb_idx) {
                    r.fill_rounded_rect(brc, pxf(7.0, scale), col_hover);
                }
                r.draw_text(label, brc, pxf(12.5, scale), FontKind::Regular, Align::Center, col_text, true);
                new_hitboxes.push(HitRect {
                    rect: brc.to_rect(),
                    action: HitAction::Breadcrumb(target.clone()),
                });
                bx += w_est;
                if idx + 1 < parts.len() {
                    r.draw_text(
                        "\u{E76C}",
                        RectF::new(bx, addr_rc.y, pxf(14.0, scale), addr_rc.h),
                        pxf(10.0, scale),
                        FontKind::Glyph,
                        Align::Center,
                        col_muted,
                        false,
                    );
                    bx += pxf(14.0, scale);
                }
            }
        }

        // Search pill
        let search_pill_r = search_rc.h * 0.5;
        r.draw_liquid_glass_panel(
            search_rc,
            search_pill_r,
            col_input_bg,
            col_card_bot,
            col_sheen_top,
            if snap.focus == TextFocus::FilterInput { col_accent } else { col_rim_top },
            col_rim_mid,
            col_rim_bot,
        );
        if snap.focus == TextFocus::FilterInput {
            r.stroke_rounded_rect(search_rc.inset(0.5, 0.5), search_pill_r - 0.5, col_accent, 1.3);
        }
        new_hitboxes.push(HitRect {
            rect: search_rc.to_rect(),
            action: HitAction::SearchBox,
        });
        vectors::draw_search_glyph(
            r,
            RectF::new(
                search_rc.x + pxf(11.0, scale),
                search_rc.y + (search_rc.h - pxf(14.0, scale)) * 0.5,
                pxf(14.0, scale),
                pxf(14.0, scale),
            ),
            if snap.focus == TextFocus::FilterInput { col_accent } else { col_muted },
        );
        let s_txt_rc = RectF::new(
            search_rc.x + pxf(32.0, scale),
            search_rc.y,
            search_rc.w - pxf(44.0, scale),
            search_rc.h,
        );
        if snap.focus == TextFocus::FilterInput {
            let disp = format!("{}|", snap.edit_buf);
            r.draw_text(&disp, s_txt_rc, pxf(12.5, scale), FontKind::Regular, Align::Left, col_text, true);
        } else if !snap.filter_text.is_empty() {
            r.draw_text(&snap.filter_text, s_txt_rc, pxf(12.5, scale), FontKind::Regular, Align::Left, col_text, true);
        } else {
            let ph = format!("Search {}", snap.loc.title());
            r.draw_text(&ph, s_txt_rc, pxf(12.5, scale), FontKind::Regular, Align::Left, col_muted, true);
        }

        // 3. Command Bar (Floating Inset Liquid Glass Squircle Strip)
        let cmd_top = nav_top + nav_h;
        let cmd_panel = RectF::new(
            pxf(8.0, scale),
            cmd_top + pxf(2.0, scale),
            (width - pxf(16.0, scale)).max(40.0),
            cmd_h - pxf(4.0, scale),
        );
        r.draw_liquid_glass_panel(
            cmd_panel,
            pxf(11.0, scale),
            col_cmd_bg,
            col_card_bot,
            col_sheen_top,
            col_rim_top,
            col_rim_mid,
            col_rim_bot,
        );

        let compact_cmd = width < pxf(1010.0, scale);
        let mut cmds: Vec<(&str, String, HitAction, bool, bool, bool)> = Vec::with_capacity(16);
        if snap.selected_archive_count > 0 && snap.selected_count == snap.selected_archive_count {
            let extract_label = if snap.selected_archive_count > 1 {
                format!("Extract ({})", snap.selected_archive_count)
            } else {
                "Extract".to_string()
            };
            cmds.push(("\u{E898}", extract_label, HitAction::CmdExtract, true, false, false));
            cmds.push(("\u{E8B7}", "Extract here".to_string(), HitAction::CmdExtractHere, false, false, true));
        } else if snap.selected_count > 0 {
            let compress_label = if snap.selected_count > 1 {
                format!("Compress ({})", snap.selected_count)
            } else {
                "Compress".to_string()
            };
            cmds.push(("\u{E8DE}", compress_label, HitAction::CmdCompressMenu, true, false, false));
        } else {
            cmds.push(("\u{E8F4}", "New".to_string(), HitAction::CmdNewFolder, true, false, false));
        }
        cmds.extend([
            ("\u{E8C6}", "Cut".to_string(), HitAction::CmdCut, false, true, true),
            ("\u{E8C8}", "Copy".to_string(), HitAction::CmdCopy, false, false, true),
            ("\u{E77F}", "Paste".to_string(), HitAction::CmdPaste, false, false, true),
            ("\u{E8AC}", "Rename".to_string(), HitAction::CmdRename, false, false, true),
            ("\u{E74D}", "Delete".to_string(), HitAction::CmdDelete, false, false, true),
            ("\u{E7A7}", "Undo".to_string(), HitAction::CmdUndo, snap.can_undo, false, true),
            (
                "\u{E8CB}",
                "Sort".to_string(),
                HitAction::CmdSortMenu,
                snap.active_group_by != GroupBy::None,
                true,
                false,
            ),
            (
                if snap.active_view_mode == ViewMode::ThumbnailGrid { "\u{E8FD}" } else { "\u{F0E2}" },
                if snap.active_view_mode == ViewMode::ThumbnailGrid { "Grid" } else { "Details" }.to_string(),
                HitAction::CmdViewMode,
                snap.active_view_mode == ViewMode::ThumbnailGrid,
                false,
                false,
            ),
            ("\u{E89F}", "Split".to_string(), HitAction::CmdDualPane, snap.dual_pane, false, false),
            ("\u{E7B3}", "Hidden".to_string(), HitAction::CmdToggleHidden, snap.show_hidden, false, false),
            ("\u{E74E}", "Session".to_string(), HitAction::CmdSessionToggle, snap.restore_session, false, false),
            ("\u{E756}", "Terminal".to_string(), HitAction::CmdTerminal, false, true, false),
            ("\u{E721}", "QuickSearch".to_string(), HitAction::CmdQuickSearch, false, false, false),
        ]);
        let mut cx = cmd_panel.x + pxf(6.0, scale);
        let c_btn_h = (cmd_panel.h - pxf(6.0, scale)).max(22.0);
        let c_btn_y = cmd_panel.y + (cmd_panel.h - c_btn_h) * 0.5;
        for (glyph, label, act, accented, div_before, icon_when_compact) in cmds {
            if div_before {
                r.draw_line(
                    cx + pxf(1.5, scale),
                    c_btn_y + pxf(5.0, scale),
                    cx + pxf(1.5, scale),
                    c_btn_y + c_btn_h - pxf(5.0, scale),
                    col_hairline,
                    1.0,
                );
                cx += pxf(7.0, scale);
            }
            let icon_only = compact_cmd && icon_when_compact;
            let bw = if icon_only {
                pxf(30.0, scale)
            } else {
                let lw = r.measure_text_width(&label, pxf(12.0, scale), FontKind::Regular);
                lw + pxf(30.0, scale)
            };
            if cx + bw > cmd_panel.x + cmd_panel.w - pxf(6.0, scale) {
                break;
            }
            let rc = RectF::new(cx, c_btn_y, bw, c_btn_h);
            let hb_idx = new_hitboxes.len();
            if accented {
                r.draw_liquid_glass_panel(
                    rc,
                    pxf(8.0, scale),
                    col_selected_top,
                    col_selected_bot,
                    col_sheen_top,
                    col_accent.with_alpha(0.65),
                    col_rim_mid,
                    col_rim_bot,
                );
            } else if snap.prev_hover == Some(hb_idx) {
                r.fill_rounded_rect(rc, pxf(8.0, scale), col_hover);
            }
            let g_box = if icon_only {
                rc.inset(pxf(7.5, scale), pxf(6.0, scale))
            } else {
                RectF::new(rc.x + pxf(6.0, scale), rc.y + (rc.h - pxf(15.0, scale)) * 0.5, pxf(15.0, scale), pxf(15.0, scale))
            };
            let g_col = if accented { col_text } else { col_accent };
            let drew_vec = match &act {
                HitAction::CmdExtract | HitAction::CmdExtractHere => {
                    vectors::draw_extract_icon(r, g_box, g_col);
                    true
                }
                HitAction::CmdCompressMenu => {
                    vectors::draw_compress_icon(r, g_box, g_col);
                    true
                }
                HitAction::CmdViewMode => {
                    if snap.active_view_mode == ViewMode::ThumbnailGrid {
                        vectors::draw_view_grid_icon(r, g_box, g_col);
                    } else {
                        vectors::draw_view_list_icon(r, g_box, g_col);
                    }
                    true
                }
                HitAction::CmdDualPane => {
                    vectors::draw_split_pane_icon(r, g_box, g_col);
                    true
                }
                HitAction::CmdTerminal => {
                    vectors::draw_terminal_icon(r, g_box, g_col);
                    true
                }
                HitAction::CmdQuickSearch => {
                    vectors::draw_search_glyph(r, g_box, g_col);
                    true
                }
                HitAction::CmdDelete => {
                    vectors::draw_trash_icon(r, g_box, true, g_col);
                    true
                }
                _ => false,
            };
            if icon_only {
                if !drew_vec {
                    r.draw_text(
                        glyph,
                        rc,
                        pxf(13.5, scale),
                        FontKind::Glyph,
                        Align::Center,
                        g_col,
                        false,
                    );
                }
            } else {
                if !drew_vec {
                    r.draw_text(
                        glyph,
                        RectF::new(rc.x + pxf(5.0, scale), rc.y, pxf(18.0, scale), rc.h),
                        pxf(13.5, scale),
                        FontKind::Glyph,
                        Align::Center,
                        g_col,
                        false,
                    );
                }
                r.draw_text(
                    &label,
                    RectF::new(rc.x + pxf(24.0, scale), rc.y, rc.w - pxf(27.0, scale), rc.h),
                    pxf(12.0, scale),
                    if accented { FontKind::Medium } else { FontKind::Regular },
                    Align::Left,
                    col_text,
                    false,
                );
            }
            new_hitboxes.push(HitRect {
                rect: rc.to_rect(),
                action: act,
            });
            cx += bw + pxf(3.0, scale);
        }

        let body_top = cmd_top + cmd_h;
        let body_bottom = height - status_h;
        let body_h = (body_bottom - body_top).max(1.0);

        // 4. Floating Inset Liquid Glass Sidebar
        let sb_card = RectF::new(
            pxf(8.0, scale),
            body_top + pxf(6.0, scale),
            (sidebar_w - pxf(12.0, scale)).max(40.0),
            (body_h - pxf(12.0, scale)).max(40.0),
        );
        sb_rect_out = sb_card.to_rect();
        r.draw_liquid_glass_panel(
            sb_card,
            pxf(14.0, scale),
            col_sidebar_top,
            col_sidebar_bot,
            col_sheen_top,
            col_rim_top,
            col_rim_mid,
            col_rim_bot,
        );
        let sb_clip = sb_card.inset(pxf(2.0, scale), pxf(4.0, scale));
        r.push_clip(sb_clip);

        let sb_row_h = pxf(30.0, scale);
        let row_x = sb_card.x + pxf(8.0, scale);
        let row_w = (sb_card.w - pxf(16.0, scale)).max(20.0);
        let start_sy = sb_card.y + pxf(8.0, scale);
        let mut sy = start_sy - snap.sidebar_scroll_y.max(0) as f32;

        let draw_sb_row = |r: &mut D2dRenderer,
                           new_hitboxes: &mut Vec<HitRect>,
                           rc: RectF,
                           label: &str,
                           icon_target: &str,
                           active: bool,
                           bold: bool,
                           act: HitAction| {
            if rc.y + rc.h < sb_clip.y || rc.y > sb_clip.y + sb_clip.h {
                return;
            }
            let hb_idx = new_hitboxes.len();
            let is_drop = snap.drop_hover == Some(hb_idx);
            if is_drop {
                r.draw_liquid_glass_panel(
                    rc,
                    pxf(9.0, scale),
                    col_drop_fill,
                    col_selected_bot,
                    col_sheen_top,
                    col_accent,
                    col_rim_mid,
                    col_rim_bot,
                );
            } else if active {
                r.draw_liquid_glass_panel(
                    rc,
                    pxf(9.0, scale),
                    col_selected_top,
                    col_selected_bot,
                    col_sheen_top,
                    col_rim_top,
                    col_rim_mid,
                    col_rim_bot,
                );
                r.fill_rounded_rect(
                    RectF::new(
                        rc.x + pxf(3.0, scale),
                        rc.y + pxf(7.0, scale),
                        pxf(3.0, scale),
                        rc.h - pxf(14.0, scale),
                    ),
                    1.5,
                    col_accent,
                );
            } else if snap.prev_hover == Some(hb_idx) {
                r.fill_rounded_rect(rc, pxf(9.0, scale), col_hover);
            }
            draw_icon_d2d(
                r,
                snap.icons.get_or_queue_path(icon_target, 18),
                RectF::new(rc.x + pxf(10.0, scale), rc.y + (rc.h - icon18) * 0.5, icon18, icon18),
            );
            r.draw_text(
                label,
                RectF::new(rc.x + pxf(34.0, scale), rc.y, (rc.w - pxf(40.0, scale)).max(12.0), rc.h),
                pxf(12.5, scale),
                if bold || active { FontKind::Medium } else { FontKind::Regular },
                Align::Left,
                col_text,
                true,
            );
            if let Some(hit_rc) = rect_intersection(rc, sb_clip) {
                new_hitboxes.push(HitRect {
                    rect: hit_rc.to_rect(),
                    action: act,
                });
            }
        };

        // 4a. This PC
        draw_sb_row(
            r,
            &mut new_hitboxes,
            RectF::new(row_x, sy, row_w, sb_row_h),
            "This PC",
            "__THIS_PC__",
            snap.loc == Location::ThisPc,
            true,
            HitAction::SidebarItem("__THIS_PC__".to_string()),
        );
        sy += sb_row_h + pxf(4.0, scale);

        // 4b. Quick Access header (drop target to pin) + Pin (+) button
        let qa_hdr_h = pxf(22.0, scale);
        let qa_hdr_rc = RectF::new(row_x, sy, row_w, qa_hdr_h);
        let can_pin_current = matches!(&snap.loc, Location::Dir(d) if !is_wsl_root(d) && !is_quick_access_pinned(&snap.quick_dirs, d));
        if qa_hdr_rc.y + qa_hdr_rc.h >= sb_clip.y && qa_hdr_rc.y <= sb_clip.y + sb_clip.h {
            let qa_hdr_hb = new_hitboxes.len();
            let qa_drop = snap.drop_hover == Some(qa_hdr_hb);
            if let Some(hit_rc) = rect_intersection(qa_hdr_rc, sb_clip) {
                new_hitboxes.push(HitRect {
                    rect: hit_rc.to_rect(),
                    action: HitAction::SidebarQuickAccessDropZone,
                });
            }
            if qa_drop {
                r.fill_rounded_rect(qa_hdr_rc, pxf(6.0, scale), col_drop_fill);
                r.stroke_rounded_rect(qa_hdr_rc.inset(0.5, 0.5), pxf(5.5, scale), col_accent, 1.0);
            }

            let mut title_right = qa_hdr_rc.x + qa_hdr_rc.w - pxf(4.0, scale);
            if can_pin_current && !qa_drop {
                let plus_w = pxf(20.0, scale);
                let btn_h = pxf(17.0, scale);
                let btn_y = qa_hdr_rc.y + (qa_hdr_h - btn_h) * 0.5;
                let plus_rc = RectF::new(qa_hdr_rc.x + qa_hdr_rc.w - plus_w, btn_y, plus_w, btn_h);
                let plus_hb = new_hitboxes.len();
                let plus_hov = snap.prev_hover == Some(plus_hb);
                r.fill_rounded_rect(
                    plus_rc,
                    btn_h * 0.5,
                    if plus_hov { col_hover } else { to_color_f(pal.pill_bg) },
                );
                r.stroke_rounded_rect(plus_rc.inset(0.5, 0.5), (btn_h * 0.5) - 0.5, col_hairline, 1.0);
                vectors::draw_plus(
                    r,
                    plus_rc.inset(pxf(5.0, scale), pxf(3.5, scale)),
                    if plus_hov { col_accent } else { col_muted },
                );
                if let Some(hit_rc) = rect_intersection(plus_rc, sb_clip) {
                    new_hitboxes.push(HitRect {
                        rect: hit_rc.to_rect(),
                        action: HitAction::SidebarPinCurrent,
                    });
                }
                title_right = plus_rc.x - pxf(4.0, scale);
            }

            r.draw_text(
                if qa_drop { "DROP TO PIN" } else { "QUICK ACCESS" },
                RectF::new(
                    qa_hdr_rc.x + pxf(6.0, scale),
                    qa_hdr_rc.y,
                    (title_right - qa_hdr_rc.x - pxf(6.0, scale)).max(30.0),
                    qa_hdr_h,
                ),
                pxf(9.5, scale),
                FontKind::SemiBold,
                Align::Left,
                if qa_drop { col_accent } else { col_muted },
                true,
            );
        }
        sy += qa_hdr_h + pxf(2.0, scale);

        // 4c. Quick Access items (direct drag-to-reorder, right-click menu, inline rename)
        let is_dragging_any = snap.sidebar_dragging_idx.is_some();
        for (qi, (label, target)) in snap.quick_dirs.iter().enumerate() {
            let rc = RectF::new(row_x, sy, row_w, sb_row_h);
            sb_quick_rects_out.push(rc.to_rect());
            let visible = rc.y + rc.h >= sb_clip.y && rc.y <= sb_clip.y + sb_clip.h;
            if visible {
                if snap.focus == TextFocus::SidebarRename && snap.sidebar_rename_idx == Some(qi) {
                    r.fill_rounded_rect(rc, pxf(9.0, scale), col_input_bg);
                    r.stroke_rounded_rect(rc.inset(0.5, 0.5), pxf(8.5, scale), col_accent, 1.3);
                    draw_icon_d2d(
                        r,
                        snap.icons.get_or_queue_path(target, 18),
                        RectF::new(rc.x + pxf(10.0, scale), rc.y + (rc.h - icon18) * 0.5, icon18, icon18),
                    );
                    let disp = format!("{}|", snap.edit_buf);
                    r.draw_text(
                        &disp,
                        RectF::new(
                            rc.x + pxf(34.0, scale),
                            rc.y,
                            (rc.w - pxf(40.0, scale)).max(12.0),
                            rc.h,
                        ),
                        pxf(12.5, scale),
                        FontKind::Regular,
                        Align::Left,
                        col_text,
                        true,
                    );
                } else {
                    let active = snap.address_text.eq_ignore_ascii_case(target);
                    let is_dragging_me = snap.sidebar_dragging_idx == Some(qi);
                    let row_hb = new_hitboxes.len();
                    let is_row_hovered = !is_dragging_any && snap.prev_hover == Some(row_hb);
                    let is_drop = snap.drop_hover == Some(row_hb);

                    if is_dragging_me {
                        r.fill_rounded_rect(rc, pxf(9.0, scale), col_accent.with_alpha(0.14));
                        r.stroke_rounded_rect(
                            rc.inset(0.5, 0.5),
                            pxf(8.5, scale),
                            col_accent.with_alpha(0.65),
                            1.0,
                        );
                    } else if is_drop {
                        r.draw_liquid_glass_panel(
                            rc,
                            pxf(9.0, scale),
                            col_drop_fill,
                            col_selected_bot,
                            col_sheen_top,
                            col_accent,
                            col_rim_mid,
                            col_rim_bot,
                        );
                    } else if active {
                        r.draw_liquid_glass_panel(
                            rc,
                            pxf(9.0, scale),
                            col_selected_top,
                            col_selected_bot,
                            col_sheen_top,
                            col_rim_top,
                            col_rim_mid,
                            col_rim_bot,
                        );
                        r.fill_rounded_rect(
                            RectF::new(
                                rc.x + pxf(3.0, scale),
                                rc.y + pxf(7.0, scale),
                                pxf(3.0, scale),
                                rc.h - pxf(14.0, scale),
                            ),
                            1.5,
                            col_accent,
                        );
                    } else if is_row_hovered {
                        r.fill_rounded_rect(rc, pxf(9.0, scale), col_hover);
                    }

                    draw_icon_d2d(
                        r,
                        snap.icons.get_or_queue_path(target, 18),
                        RectF::new(
                            rc.x + pxf(10.0, scale),
                            rc.y + (rc.h - icon18) * 0.5,
                            icon18,
                            icon18,
                        ),
                    );
                    r.draw_text(
                        label,
                        RectF::new(
                            rc.x + pxf(34.0, scale),
                            rc.y,
                            (rc.w - pxf(40.0, scale)).max(12.0),
                            rc.h,
                        ),
                        pxf(12.5, scale),
                        if active { FontKind::Medium } else { FontKind::Regular },
                        Align::Left,
                        col_text,
                        true,
                    );
                    if let Some(hit_rc) = rect_intersection(rc, sb_clip) {
                        new_hitboxes.push(HitRect {
                            rect: hit_rc.to_rect(),
                            action: HitAction::SidebarQuickItem(qi, target.clone()),
                        });
                    }
                }
            }
            sy += sb_row_h + pxf(2.0, scale);
        }

        if snap.quick_dirs.is_empty() {
            let empty_rc = RectF::new(row_x, sy, row_w, sb_row_h);
            if empty_rc.y + empty_rc.h >= sb_clip.y && empty_rc.y <= sb_clip.y + sb_clip.h {
                let hint_hb = new_hitboxes.len();
                let hint_drop = snap.drop_hover == Some(hint_hb);
                r.fill_rounded_rect(
                    empty_rc,
                    pxf(8.0, scale),
                    if hint_drop {
                        col_drop_fill
                    } else {
                        to_color_f(pal.pill_bg)
                    },
                );
                r.stroke_rounded_rect(
                    empty_rc.inset(0.5, 0.5),
                    pxf(7.5, scale),
                    if hint_drop { col_accent } else { col_hairline },
                    1.0,
                );
                r.draw_text(
                    "Drop folder here or click +",
                    empty_rc.inset(pxf(8.0, scale), 0.0),
                    pxf(11.0, scale),
                    FontKind::Regular,
                    Align::Center,
                    if hint_drop { col_accent } else { col_muted },
                    true,
                );
                if let Some(hit_rc) = rect_intersection(empty_rc, sb_clip) {
                    new_hitboxes.push(HitRect {
                        rect: hit_rc.to_rect(),
                        action: HitAction::SidebarQuickAccessDropZone,
                    });
                }
            }
            sy += sb_row_h + pxf(2.0, scale);
        }

        if let (Some(from), Some(slot)) = (snap.sidebar_dragging_idx, snap.sidebar_drag_insert_idx)
        {
            if slot != from && slot != from + 1 {
                let line_y = if let Some(rc) = sb_quick_rects_out.get(slot) {
                    rc.top as f32 - pxf(1.0, scale)
                } else if let Some(rc) = sb_quick_rects_out.last() {
                    rc.bottom as f32 + pxf(1.0, scale)
                } else {
                    sy
                };
                if line_y >= sb_clip.y && line_y <= sb_clip.y + sb_clip.h {
                    r.fill_rounded_rect(
                        RectF::new(
                            row_x + pxf(6.0, scale),
                            line_y - pxf(1.0, scale),
                            (row_w - pxf(10.0, scale)).max(12.0),
                            pxf(2.0, scale),
                        ),
                        pxf(1.0, scale),
                        col_accent,
                    );
                    r.fill_ellipse(
                        crate::d2d::PointF {
                            x: row_x + pxf(6.0, scale),
                            y: line_y,
                        },
                        pxf(2.5, scale),
                        pxf(2.5, scale),
                        col_accent,
                    );
                }
            }
        }

        // 4d. Drives
        if !snap.drives.is_empty() {
            if sy + pxf(4.0, scale) >= sb_clip.y && sy <= sb_clip.y + sb_clip.h {
                r.draw_line(
                    sb_card.x + pxf(10.0, scale),
                    sy + pxf(3.0, scale),
                    sb_card.x + sb_card.w - pxf(10.0, scale),
                    sy + pxf(3.0, scale),
                    col_hairline,
                    1.0,
                );
            }
            sy += pxf(8.0, scale);
            for drv in &snap.drives {
                let active = snap.address_text.eq_ignore_ascii_case(&drv.root);
                draw_sb_row(
                    r,
                    &mut new_hitboxes,
                    RectF::new(row_x, sy, row_w, sb_row_h),
                    &drv.label,
                    &drv.root,
                    active,
                    true,
                    HitAction::SidebarItem(drv.root.clone()),
                );
                sy += sb_row_h + pxf(2.0, scale);
            }
        }

        // 4e. Linux (WSL) + Distros (single separator)
        if sy + pxf(4.0, scale) >= sb_clip.y && sy <= sb_clip.y + sb_clip.h {
            r.draw_line(
                sb_card.x + pxf(10.0, scale),
                sy + pxf(3.0, scale),
                sb_card.x + sb_card.w - pxf(10.0, scale),
                sy + pxf(3.0, scale),
                col_hairline,
                1.0,
            );
        }
        sy += pxf(8.0, scale);
        let wsl_root = "\\\\wsl.localhost".to_string();
        draw_sb_row(
            r,
            &mut new_hitboxes,
            RectF::new(row_x, sy, row_w, sb_row_h),
            "Linux (WSL)",
            &wsl_root,
            snap.address_text.eq_ignore_ascii_case(&wsl_root),
            false,
            HitAction::SidebarItem(wsl_root.clone()),
        );
        sy += sb_row_h + pxf(2.0, scale);
        for distro in &snap.wsl_distros {
            let target = format!("\\\\wsl.localhost\\{distro}");
            let active = snap.address_text.eq_ignore_ascii_case(&target);
            draw_sb_row(
                r,
                &mut new_hitboxes,
                RectF::new(row_x, sy, row_w, sb_row_h),
                &format!("  {distro}"),
                &target,
                active,
                false,
                HitAction::SidebarItem(target.clone()),
            );
            sy += sb_row_h + pxf(2.0, scale);
        }

        sb_content_h_out =
            ((sy + snap.sidebar_scroll_y.max(0) as f32) - start_sy + pxf(16.0, scale)).ceil() as i32;
        let sb_max_scroll = (sb_content_h_out - sb_card.h.round() as i32).max(0);
        sb_scroll_out = snap.sidebar_scroll_y.clamp(0, sb_max_scroll);

        r.pop_clip();

        // 5. Floating Inset Main Content Pane(s)
        let main_left = sb_card.x + sb_card.w + pxf(8.0, scale);
        let main_top = sb_card.y;
        let main_w = (width - main_left - pxf(8.0, scale)).max(40.0);
        let main_h = sb_card.h;

        if snap.dual_pane {
            let split_gap = pxf(6.0, scale);
            let left_w = ((main_w - split_gap) * snap.split_ratio.clamp(0.2, 0.8))
                .round()
                .max(40.0);
            let right_w = (main_w - left_w - split_gap).max(40.0);
            let left_rc = RectF::new(main_left, main_top, left_w, main_h);
            let split_rc = RectF::new(main_left + left_w, main_top, split_gap, main_h);
            let right_rc = RectF::new(main_left + left_w + split_gap, main_top, right_w, main_h);

            let (l0, s0) = paint_pane(
                r,
                &pal,
                &snap,
                0,
                &snap.panes[0],
                left_rc,
                snap.active_pane == 0,
                true,
                scale,
                &mut new_hitboxes,
            );
            new_layouts[0] = l0;
            clamped_scrolls[0] = s0;

            let sp_idx = new_hitboxes.len();
            let sp_hov = snap.prev_hover == Some(sp_idx);
            let handle_h = pxf(42.0, scale).min(main_h * 0.4);
            let handle_w = pxf(3.0, scale);
            r.fill_rounded_rect(
                RectF::new(
                    split_rc.x + (split_rc.w - handle_w) * 0.5,
                    main_top + (main_h - handle_h) * 0.5,
                    handle_w,
                    handle_h,
                ),
                handle_w * 0.5,
                if sp_hov { col_accent } else { col_rim_top },
            );
            new_hitboxes.push(HitRect {
                rect: split_rc.to_rect(),
                action: HitAction::PaneSplitter,
            });

            let (l1, s1) = paint_pane(
                r,
                &pal,
                &snap,
                1,
                &snap.panes[1],
                right_rc,
                snap.active_pane == 1,
                true,
                scale,
                &mut new_hitboxes,
            );
            new_layouts[1] = l1;
            clamped_scrolls[1] = s1;
        } else {
            let full_rc = RectF::new(main_left, main_top, main_w, main_h);
            let (l0, s0) = paint_pane(
                r,
                &pal,
                &snap,
                0,
                &snap.panes[0],
                full_rc,
                true,
                false,
                scale,
                &mut new_hitboxes,
            );
            new_layouts[0] = l0;
            clamped_scrolls[0] = s0;
        }

        // 6. Status Bar + Liquid Glass RAM Pill
        r.draw_line(pxf(12.0, scale), body_bottom, width - pxf(12.0, scale), body_bottom, col_hairline, 1.0);

        let (ws_mb, priv_mb) = get_memory_usage_mb();
        let active_snap = &snap.panes[snap.active_pane.min(1)];
        let sel_count = active_snap.selected.len();
        let sel_bytes: u64 = active_snap
            .selected
            .iter()
            .filter_map(|&row| {
                active_snap
                    .filtered_indices
                    .get(row)
                    .and_then(|&ei| active_snap.entries.get(ei))
            })
            .filter(|e| !e.is_dir)
            .map(|e| e.size)
            .sum();

        let left_status = if let Some(note) = &snap.status_note {
            note.clone()
        } else if active_snap.loc == Location::ThisPc {
            format!("{} drives", snap.drives.len())
        } else if sel_count > 0 {
            format!(
                "{} items   |   {} selected ({})",
                active_snap.filtered_indices.len(),
                sel_count,
                format_size(sel_bytes)
            )
        } else {
            format!("{} items", active_snap.filtered_indices.len())
        };

        let mem_txt = format!("RAM: {ws_mb:.1} MB WS / {priv_mb:.1} MB Priv");
        let mem_tw = r.measure_text_width(&mem_txt, pxf(11.0, scale), FontKind::Medium);
        let ram_pill_w = (mem_tw + pxf(20.0, scale)).min((width * 0.45).max(120.0));
        let ram_pill_h = pxf(20.0, scale);
        let ram_pill_rc = RectF::new(
            width - ram_pill_w - pxf(10.0, scale),
            body_bottom + (status_h - ram_pill_h) * 0.5,
            ram_pill_w,
            ram_pill_h,
        );
        r.draw_liquid_glass_panel(
            ram_pill_rc,
            ram_pill_h * 0.5,
            col_card_top,
            col_card_bot,
            col_sheen_top,
            col_rim_top,
            col_rim_mid,
            col_rim_bot,
        );
        r.draw_text(
            &mem_txt,
            ram_pill_rc,
            pxf(11.0, scale),
            FontKind::Medium,
            Align::Center,
            col_muted,
            false,
        );

        let settings_w = pxf(24.0, scale);
        let settings_rc = RectF::new(
            ram_pill_rc.x - settings_w - pxf(6.0, scale),
            ram_pill_rc.y,
            settings_w,
            ram_pill_h,
        );
        let settings_hb = new_hitboxes.len();
        let settings_hov = snap.prev_hover == Some(settings_hb);
        r.draw_liquid_glass_panel(
            settings_rc,
            ram_pill_h * 0.5,
            if snap.theme_picker_open {
                col_selected_top
            } else if settings_hov {
                col_hover
            } else {
                col_card_top
            },
            if snap.theme_picker_open {
                col_selected_bot
            } else {
                col_card_bot
            },
            col_sheen_top,
            col_rim_top,
            col_rim_mid,
            col_rim_bot,
        );
        vectors::draw_settings_gear(
            r,
            settings_rc.inset(pxf(4.5, scale), pxf(3.0, scale)),
            if snap.theme_picker_open { col_accent } else { col_muted },
        );
        new_hitboxes.push(HitRect {
            rect: settings_rc.to_rect(),
            action: HitAction::SettingsToggle,
        });

        r.draw_text(
            &left_status,
            RectF::new(pxf(14.0, scale), body_bottom, (settings_rc.x - pxf(20.0, scale)).max(60.0), status_h),
            pxf(11.5, scale),
            FontKind::Regular,
            Align::Left,
            col_muted,
            true,
        );

        // 7. QuickLook Preview Overlay
        if snap.preview.open {
            clamped_preview_scroll =
                paint_preview_overlay(r, &pal, &snap, width, height, scale, &mut new_hitboxes);
        }

        // 8. Theme Switcher Overlay
        if snap.theme_picker_open {
            clamped_theme_scroll = paint_theme_overlay(
                r,
                &pal,
                &snap,
                width,
                height,
                scale,
                ws_mb,
                priv_mb,
                &mut new_hitboxes,
            );
        }

        let _ = r.end_draw();
    });

    let mut guard = STATE.lock();
    if let Some(state) = guard.as_mut() {
        state.hitboxes = new_hitboxes;
        state.sidebar_rect = sb_rect_out;
        state.sidebar_content_h = sb_content_h_out;
        state.sidebar_scroll_y = sb_scroll_out;
        state.sidebar_quick_rects = sb_quick_rects_out;
        state.pane_layouts = new_layouts;
        state.panes.panes[0].content_total_h = state.pane_layouts[0].content_total_h;
        state.panes.panes[0].content_view_h = state.pane_layouts[0].content_view_h;
        state.panes.panes[1].content_total_h = state.pane_layouts[1].content_total_h;
        state.panes.panes[1].content_view_h = state.pane_layouts[1].content_view_h;
        state.panes.panes[0].tab_mut().scroll_y = clamped_scrolls[0];
        if state.panes.enabled {
            state.panes.panes[1].tab_mut().scroll_y = clamped_scrolls[1];
        }
        if state.preview.open {
            state.preview.scroll_y = clamped_preview_scroll;
        }
        if state.theme_picker_open {
            state.theme_picker_scroll = clamped_theme_scroll;
        }
    }
}
