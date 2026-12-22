use crate::d2d::IconPixels;
use parking_lot::Mutex;
use rust_taskbar::config::Config;
use rust_taskbar::model::parse_icon_resource_index;
use rust_taskbar::theme::{
    parse_apps_use_light_theme_dword, parse_colorization_argb, BackdropKind, RgbColor, ThemeMode,
    DEFAULT_ACCENT_RGB,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::mem::{size_of, zeroed};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::Instant;
use windows::core::{GUID, Interface, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmGetColorizationColor, DwmSetWindowAttribute,
    DWMWINDOWATTRIBUTE, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, SetFocus, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, VIRTUAL_KEY,
    VK_CONTROL, VK_DOWN, VK_LEFT, VK_LWIN, VK_RIGHT, VK_RWIN, VK_UP,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PROPERTYKEY};
use windows::Win32::UI::Shell::{
    ExtractIconExW, IShellItemImageFactory, IShellLinkW, SHCreateItemFromParsingName,
    SHGetFileInfoW, ShellExecuteW, ShellLink, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
    SHGFI_SMALLICON, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SLGP_RAWPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, CopyIcon, DestroyIcon, FindWindowW,
    GetClassLongPtrW, GetForegroundWindow, GetIconInfo, GetWindowThreadProcessId, LoadIconW,
    LoadImageW, PostMessageW, SendMessageTimeoutW, SetForegroundWindow, SetWindowPos, ASFW_ANY,
    GCLP_HICON, GCLP_HICONSM, HICON, HWND_BROADCAST, ICONINFO, ICON_BIG, ICON_SMALL, ICON_SMALL2,
    IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, LR_LOADFROMFILE, SMTO_ABORTIFHUNG,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNORMAL,
    WM_GETICON, WM_SETTINGCHANGE,
};

pub const WM_APP_TOGGLE_START: u32 = 0x8000 + 4; // matches quicksearch::ui::WM_APP_TOGGLE_START
pub const WINLITE_INJECT_TAG: usize = 0x574C_5442;

pub use win_lite_core::win_util::{
    apply_window_shape, get_memory_usage_mb, hbitmap_to_pbgra, to_wide, trim_working_set,
    WindowShape,
};

pub fn module_handle() -> windows::Win32::Foundation::HMODULE {
    unsafe { GetModuleHandleW(PCWSTR::null()).unwrap_or_default() }
}

pub fn load_embedded_app_icon(size: i32) -> HICON {
    unsafe {
        if let Ok(h) = LoadImageW(
            module_handle(),
            PCWSTR(1 as *const u16),
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        ) {
            if !h.0.is_null() {
                return HICON(h.0);
            }
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

pub fn force_foreground(hwnd: HWND) {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let attached =
            fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);
        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
    }
}

/// Applies Windows 11 DWM backdrop (Acrylic/Mica/MicaAlt/None) and border styling.
pub fn apply_acrylic_backdrop(
    hwnd: HWND,
    mode: ThemeMode,
    backdrop: BackdropKind,
    rounded: bool,
    border_colorref: u32,
) {
    unsafe {
        let margins = if backdrop == BackdropKind::None {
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

        let dark: i32 = i32::from(mode == ThemeMode::Dark);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const _,
            size_of::<i32>() as u32,
        );

        let corner = if rounded {
            DWMWCP_ROUND.0
        } else {
            DWMWCP_DONOTROUND.0
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const _,
            size_of::<i32>() as u32,
        );

        // DWMWA_SYSTEMBACKDROP_TYPE = 38 (disable legacy WCA blur so ClearGlass is pure 0-blur Sheet-of-Glass).
        win_lite_core::win_util::apply_window_composition_blur(hwnd, false);
        let backdrop_val: i32 = backdrop.dwm_system_backdrop_value();
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(38),
            &backdrop_val as *const _ as *const _,
            size_of::<i32>() as u32,
        );
        win_lite_core::win_util::apply_clear_glass_alpha(hwnd, backdrop == BackdropKind::ClearGlass);

        let border: u32 = if backdrop == BackdropKind::None {
            border_colorref
        } else {
            0xFFFF_FFFE
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border as *const _ as *const _,
            size_of::<u32>() as u32,
        );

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
}

/// Applies a capsule pill region to a popup/OSD window and disables DWM default corner rounding.
pub fn apply_pill_window_region(hwnd: HWND, w: i32, h: i32) {
    apply_window_shape(hwnd, WindowShape::SpotlightPill, w, h);
}

/// Enables native dark Win32 `TrackPopupMenu` via `uxtheme.dll` ordinals 135/136.
pub fn enable_dark_win32_menus(dark: bool) {
    win_lite_core::theme::win::apply_native_menu_theme(if dark { ThemeMode::Dark } else { ThemeMode::Light });
}

pub fn read_hkcu_dword(subkey: &str, name: &str) -> Option<u32> {
    let subkey_w = to_wide(subkey);
    let name_w = to_wide(name);
    unsafe {
        let mut hkey = zeroed();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let mut val: u32 = 0;
        let mut sz = size_of::<u32>() as u32;
        let mut rtype = REG_DWORD;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut rtype),
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut sz),
        )
        .is_ok()
            && rtype == REG_DWORD;
        let _ = RegCloseKey(hkey);
        if ok {
            Some(val)
        } else {
            None
        }
    }
}

pub fn write_hkcu_dword(subkey: &str, name: &str, val: u32) -> bool {
    let subkey_w = to_wide(subkey);
    let name_w = to_wide(name);
    unsafe {
        let mut hkey = zeroed();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        )
        .is_err()
        {
            return false;
        }
        let bytes = std::slice::from_raw_parts(&val as *const u32 as *const u8, size_of::<u32>());
        let ok = RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), 0, REG_DWORD, Some(bytes)).is_ok();
        let _ = RegCloseKey(hkey);
        ok
    }
}

pub fn read_hkcu_binary(subkey: &str, name: &str) -> Option<Vec<u8>> {
    let subkey_w = to_wide(subkey);
    let name_w = to_wide(name);
    unsafe {
        let mut hkey = zeroed();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let mut sz: u32 = 0;
        let mut rtype = REG_BINARY;
        let probe_ok = RegQueryValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut rtype),
            None,
            Some(&mut sz),
        )
        .is_ok()
            && rtype == REG_BINARY
            && sz > 0;
        if !probe_ok {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u8; sz as usize];
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut rtype),
            Some(buf.as_mut_ptr()),
            Some(&mut sz),
        )
        .is_ok()
            && rtype == REG_BINARY;
        let _ = RegCloseKey(hkey);
        if ok {
            buf.truncate(sz as usize);
            Some(buf)
        } else {
            None
        }
    }
}

pub fn read_hkcu_string(subkey: &str, name: &str) -> Option<String> {
    let subkey_w = to_wide(subkey);
    let name_w = to_wide(name);
    unsafe {
        let mut hkey = zeroed();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let mut sz: u32 = 0;
        let mut rtype = REG_SZ;
        let probe_ok = RegQueryValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut rtype),
            None,
            Some(&mut sz),
        )
        .is_ok()
            && rtype == REG_SZ
            && sz >= 2;
        if !probe_ok {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u8; sz as usize];
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut rtype),
            Some(buf.as_mut_ptr()),
            Some(&mut sz),
        )
        .is_ok()
            && rtype == REG_SZ;
        let _ = RegCloseKey(hkey);
        if !ok {
            return None;
        }
        buf.truncate(sz as usize);
        let u16s: Vec<u16> = buf
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let trimmed = String::from_utf16_lossy(&u16s)
            .trim_end_matches('\0')
            .trim()
            .to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }
}

pub fn read_system_theme_and_accent() -> (ThemeMode, RgbColor) {
    let val = read_hkcu_dword(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "AppsUseLightTheme",
    );
    let mode = parse_apps_use_light_theme_dword(val);

    let mut color: u32 = 0;
    let mut opaque = BOOL(0);
    let accent = unsafe {
        if DwmGetColorizationColor(&mut color, &mut opaque).is_ok() {
            parse_colorization_argb(color)
        } else {
            DEFAULT_ACCENT_RGB
        }
    };
    (mode, accent)
}

pub fn toggle_windows_theme_mode() -> ThemeMode {
    let (cur, _) = read_system_theme_and_accent();
    let next_val = match cur {
        ThemeMode::Dark => 1u32,
        ThemeMode::Light => 0u32,
    };
    let subkey = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
    let _ = write_hkcu_dword(subkey, "AppsUseLightTheme", next_val);
    let _ = write_hkcu_dword(subkey, "SystemUsesLightTheme", next_val);

    let msg_w = to_wide("ImmersiveColorSet");
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(msg_w.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            200,
            None,
        );
        let theme_msg = windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(PCWSTR(
            to_wide(rust_taskbar::theme::WINLITE_THEME_BROADCAST_MSG).as_ptr(),
        ));
        if theme_msg != 0 {
            let _ = PostMessageW(HWND_BROADCAST, theme_msg, WPARAM(0), LPARAM(0));
        }
    }
    if next_val == 0 {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    }
}

const PKEY_APPUSERMODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

unsafe fn read_link_aumid(link: &IShellLinkW) -> Option<String> {
    let store: IPropertyStore = link.cast().ok()?;
    let pv = store.GetValue(&PKEY_APPUSERMODEL_ID).ok()?;
    let s = pv.to_string();
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn read_lnk_aumid(lnk_path: &str) -> Option<String> {
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let res = (|| -> Option<String> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let pf: IPersistFile = link.cast().ok()?;
            let wide = to_wide(lnk_path);
            pf.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
            read_link_aumid(&link)
        })();
        if com_ok {
            CoUninitialize();
        }
        res
    }
}

pub fn resolve_lnk_target(lnk_path: &str) -> Option<(String, String, Option<String>)> {
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let res = (|| -> Option<(String, String, Option<String>)> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let pf: IPersistFile = link.cast().ok()?;
            let wide = to_wide(lnk_path);
            pf.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;

            let mut target_buf = [0u16; 520];
            let _ = link.GetPath(&mut target_buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32);
            let nul_t = target_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(target_buf.len());
            let target = String::from_utf16_lossy(&target_buf[..nul_t]);

            let mut args_buf = [0u16; 520];
            let _ = link.GetArguments(&mut args_buf);
            let nul_a = args_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(args_buf.len());
            let args = String::from_utf16_lossy(&args_buf[..nul_a]);

            let aumid = read_link_aumid(&link);

            if target.is_empty() {
                None
            } else {
                Some((target, args, aumid))
            }
        })();
        if com_ok {
            CoUninitialize();
        }
        res
    }
}

pub fn shell_open(target: &str, args: &str) {
    let verb_w = to_wide("open");
    let file_w = to_wide(target);
    let args_w = if args.is_empty() {
        None
    } else {
        Some(to_wide(args))
    };
    unsafe {
        let _ = ShellExecuteW(
            None,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(file_w.as_ptr()),
            args_w
                .as_ref()
                .map(|v| PCWSTR(v.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn launch_app(target: &str, args: &str, cfg: &Config) {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return;
    }
    let low = trimmed.to_ascii_lowercase();
    if low == "explorer.exe" || low.ends_with("\\explorer.exe") {
        if let Some(exp) = cfg.resolved_rust_explorer() {
            shell_open(&exp, args);
            return;
        }
    }
    if Path::new(trimmed).exists()
        || low.starts_with("ms-settings:")
        || low.starts_with("shell:")
        || low.starts_with("http")
    {
        shell_open(trimmed, args);
        return;
    }
    shell_open(trimmed, args);
}

pub fn toggle_quicksearch_start(cfg: &Config) {
    let class_w = to_wide("QuickSearchPopupClass");
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) {
            if !hwnd.0.is_null() {
                let _ = PostMessageW(hwnd, WM_APP_TOGGLE_START, WPARAM(0), LPARAM(0));
                return;
            }
        }
    }
    if let Some(qs) = cfg.resolved_quicksearch() {
        shell_open(&qs, "");
    } else {
        // Fallback: tap Windows key cleanly via SendInput
        send_single_key(VK_LWIN);
    }
}

pub fn send_single_key(vk: VIRTUAL_KEY) {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    unsafe {
        let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

/// Sends `Win + <vk>` (e.g., `Win + B` to focus the Windows 11 system tray).
pub fn send_win_key_combo(vk: u16) {
    let k = VIRTUAL_KEY(vk);
    let make = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [
        make(VK_LWIN, false),
        make(k, false),
        make(k, true),
        make(VK_LWIN, true),
    ];
    unsafe {
        let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

pub fn broadcast_winlite_theme_changed() {
    win_lite_core::theme::win::broadcast_theme_changed();
}

fn is_extended_vk(vk: VIRTUAL_KEY) -> bool {
    matches!(vk, VK_LWIN | VK_RWIN | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN)
}

fn make_tagged_key_input(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if is_extended_vk(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) as u16 };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: WINLITE_INJECT_TAG,
            },
        },
    }
}

pub fn send_single_key_tagged(vk: VIRTUAL_KEY) {
    let inputs = [
        make_tagged_key_input(vk, false),
        make_tagged_key_input(vk, true),
    ];
    unsafe {
        let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

pub fn inject_dummy_mask_key() {
    send_single_key_tagged(VIRTUAL_KEY(0xE8));
}

pub fn send_win_ctrl_key(vk: u16) {
    let k = VIRTUAL_KEY(vk);
    let inputs = [
        make_tagged_key_input(VK_LWIN, false),
        make_tagged_key_input(VK_CONTROL, false),
        make_tagged_key_input(k, false),
        make_tagged_key_input(k, true),
        make_tagged_key_input(VK_CONTROL, true),
        make_tagged_key_input(VK_LWIN, true),
    ];
    unsafe {
        let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

#[derive(Clone)]
struct IconRequest {
    key: String,
    source: String,
    aumid: Option<String>,
    hwnd_fallback: Option<isize>,
    size: i32,
}

struct IconMap {
    cap: usize,
    icons: HashMap<String, Option<Arc<IconPixels>>>,
    failed_at: HashMap<String, (Instant, u8)>,
    order: VecDeque<String>,
    pending: HashSet<String>,
}

/// Dedicated COM STA icon extraction worker so Direct2D painting never blocks on shell I/O.
pub struct AsyncIconStore {
    map: Arc<Mutex<IconMap>>,
    tx: Sender<IconRequest>,
}

impl AsyncIconStore {
    pub fn new(notify_hwnd: HWND, notify_msg: u32) -> Self {
        let map = Arc::new(Mutex::new(IconMap {
            cap: 256,
            icons: HashMap::new(),
            failed_at: HashMap::new(),
            order: VecDeque::new(),
            pending: HashSet::new(),
        }));
        let (tx, rx) = mpsc::channel::<IconRequest>();
        let worker_map = Arc::clone(&map);
        let hwnd_raw = notify_hwnd.0 as isize;
        let pending_repaint = Arc::new(AtomicBool::new(false));
        let worker_repaint = Arc::clone(&pending_repaint);

        std::thread::spawn(move || {
            let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
            while let Ok(req) = rx.recv() {
                let mut batch = vec![req];
                while batch.len() < 16 {
                    match rx.try_recv() {
                        Ok(more) => batch.push(more),
                        Err(_) => break,
                    }
                }

                let mut any_ready = false;
                for item in batch {
                    let pixels = extract_icon_pixels(
                        &item.source,
                        item.aumid.as_deref(),
                        item.hwnd_fallback,
                        item.size,
                    )
                    .map(Arc::new);

                    let mut g = worker_map.lock();
                    g.pending.remove(&item.key);
                    if let Some(px) = pixels {
                        g.failed_at.remove(&item.key);
                        if !g.icons.contains_key(&item.key) && g.icons.len() >= g.cap {
                            if let Some(evict) = g.order.pop_front() {
                                g.icons.remove(&evict);
                            }
                        }
                        g.order.retain(|k| k != &item.key);
                        g.order.push_back(item.key.clone());
                        g.icons.insert(item.key, Some(px));
                        any_ready = true;
                    } else if item.hwnd_fallback.is_some() {
                        let attempts = g
                            .failed_at
                            .get(&item.key)
                            .map(|&(_, n)| n.saturating_add(1))
                            .unwrap_or(1);
                        if attempts >= 3 {
                            g.failed_at.remove(&item.key);
                            if !g.icons.contains_key(&item.key) && g.icons.len() >= g.cap {
                                if let Some(evict) = g.order.pop_front() {
                                    g.icons.remove(&evict);
                                }
                            }
                            g.order.retain(|k| k != &item.key);
                            g.order.push_back(item.key.clone());
                            g.icons.insert(item.key, None);
                        } else {
                            g.failed_at.insert(item.key, (Instant::now(), attempts));
                        }
                    } else {
                        g.failed_at.remove(&item.key);
                        if !g.icons.contains_key(&item.key) && g.icons.len() >= g.cap {
                            if let Some(evict) = g.order.pop_front() {
                                g.icons.remove(&evict);
                            }
                        }
                        g.order.retain(|k| k != &item.key);
                        g.order.push_back(item.key.clone());
                        g.icons.insert(item.key, None);
                    }
                }

                if any_ready && !worker_repaint.swap(true, Ordering::SeqCst) {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            notify_msg,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                    worker_repaint.store(false, Ordering::SeqCst);
                }
            }
            if com_ok {
                unsafe { CoUninitialize() };
            }
        });

        Self { map, tx }
    }

    pub fn get_or_queue(
        &self,
        cache_id: &str,
        source: &str,
        aumid: Option<&str>,
        hwnd_fallback: Option<isize>,
        size: i32,
    ) -> Option<(String, Arc<IconPixels>)> {
        let aumid_clean = aumid.map(str::trim).filter(|s| !s.is_empty());
        let key = format!("{cache_id}|{source}|{}@{size}", aumid_clean.unwrap_or(""));
        let mut g = self.map.lock();
        if let Some(cached) = g.icons.get(&key) {
            return cached.as_ref().map(|px| (key, Arc::clone(px)));
        }
        if let Some((when, _)) = g.failed_at.get(&key) {
            if when.elapsed().as_millis() < 1500 {
                return None;
            }
        }
        if g.pending.insert(key.clone()) {
            let _ = self.tx.send(IconRequest {
                key,
                source: source.to_string(),
                aumid: aumid_clean.map(str::to_string),
                hwnd_fallback,
                size,
            });
        }
        None
    }
}

fn expand_env_prefixes(input: &str) -> String {
    let mut out = input.to_string();
    for (var, env_key) in [
        ("%SystemRoot%", "SystemRoot"),
        ("%WINDIR%", "WINDIR"),
        ("%ProgramFiles(x86)%", "ProgramFiles(x86)"),
        ("%ProgramFiles%", "ProgramFiles"),
        ("%LocalAppData%", "LOCALAPPDATA"),
    ] {
        let low_out = out.to_ascii_lowercase();
        let low_var = var.to_ascii_lowercase();
        if let Some(pos) = low_out.find(&low_var) {
            if let Ok(val) = std::env::var(env_key) {
                out.replace_range(pos..pos + var.len(), &val);
            }
        }
    }
    out
}

/// Expands Windows KnownFolder GUID prefixes (from `NotifyIconSettings`) and resolves bare
/// executable names like `explorer.exe` or `Taskmgr.exe` to real disk paths for icon extraction.
pub fn expand_shell_icon_path(source: &str) -> String {
    let trimmed = source.trim().trim_matches('"');
    if trimmed.is_empty() {
        return String::new();
    }
    let expanded_env = expand_env_prefixes(trimmed);
    let trimmed = expanded_env.trim().trim_matches('"');
    let low = trimmed.to_ascii_lowercase();
    if low == "ms-settings:" {
        return "shell:AppsFolder\\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel".to_string();
    }
    if low == "explorer.exe" || low.ends_with("\\explorer.exe") {
        if let Some(exp) = Config::default().resolved_rust_explorer() {
            return exp;
        }
        return "C:\\Windows\\explorer.exe".to_string();
    }

    let known_prefixes = [
        ("{1ac14e77-02e7-4e5d-b744-2eb1ae5198b7}", "C:\\Windows\\System32"),
        ("{f38bf404-1d43-42f2-9305-67de0b28fc23}", "C:\\Windows"),
        ("{6d809377-6af0-444b-8957-a3773f0220e8}", "C:\\Program Files"),
        ("{7c5a40ef-a0fb-4bfc-874a-c0f2e0b9fa8e}", "C:\\Program Files (x86)"),
    ];
    for (guid, base) in known_prefixes {
        if low.starts_with(guid) {
            let rest = trimmed[guid.len()..].trim_start_matches(['\\', '/']);
            return format!("{base}\\{rest}");
        }
    }

    if !trimmed.contains('\\') && !trimmed.contains('/') && !trimmed.contains(':') {
        for dir in ["C:\\Windows\\System32", "C:\\Windows", "C:\\Windows\\SysWOW64"] {
            let candidate = format!("{dir}\\{trimmed}");
            if Path::new(&candidate).is_file() {
                return candidate;
            }
        }
    }

    trimmed.to_string()
}

fn well_known_system_aumid(source: &str) -> Option<&'static str> {
    let trimmed = source.trim().trim_matches('"').to_ascii_lowercase();
    if trimmed == "ms-settings:" {
        return Some("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel");
    }
    let name = trimmed.rsplit(['\\', '/']).next().unwrap_or(&trimmed);
    match name {
        "systemsettings.exe" => Some("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"),
        "wt.exe" | "windowsterminal.exe" => Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"),
        "calculatorapp.exe" | "calc.exe" => Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
        "mspaint.exe" => Some("Microsoft.Paint_8wekyb3d8bbwe!App"),
        "notepad.exe" => Some("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"),
        "snippingtool.exe" => Some("Microsoft.ScreenSketch_8wekyb3d8bbwe!App"),
        "photos.exe" | "microsoft.photos.exe" => Some("Microsoft.Windows.Photos_8wekyb3d8bbwe!App"),
        "winstore.app.exe" => Some("Microsoft.WindowsStore_8wekyb3d8bbwe!App"),
        _ => None,
    }
}

fn load_ico_file_pixels(path: &str, size: i32) -> Option<IconPixels> {
    let wide = to_wide(path);
    unsafe {
        let raw = LoadImageW(
            None,
            PCWSTR(wide.as_ptr()),
            IMAGE_ICON,
            size,
            size,
            LR_LOADFROMFILE,
        )
        .ok()?;
        let hicon = HICON(raw.0);
        let px = hicon_to_pbgra(hicon);
        let _ = DestroyIcon(hicon);
        px
    }
}

fn extract_via_extract_icon_ex(path: &str, index: i32, size: i32) -> Option<IconPixels> {
    let wide = to_wide(path);
    let mut large = HICON::default();
    let mut small = HICON::default();
    let count = unsafe {
        ExtractIconExW(
            PCWSTR(wide.as_ptr()),
            index,
            Some(&mut large),
            Some(&mut small),
            1,
        )
    };
    if count == 0 {
        return None;
    }
    let primary = if size > 20 { large } else { small };
    let secondary = if size > 20 { small } else { large };
    let px = unsafe {
        let mut out = None;
        if !primary.is_invalid() && !primary.0.is_null() {
            out = hicon_to_pbgra(primary);
        }
        if out.is_none() && !secondary.is_invalid() && !secondary.0.is_null() {
            out = hicon_to_pbgra(secondary);
        }
        if !large.is_invalid() && !large.0.is_null() {
            let _ = DestroyIcon(large);
        }
        if !small.is_invalid() && !small.0.is_null() {
            let _ = DestroyIcon(small);
        }
        out
    };
    px
}

fn extract_icon_pixels(
    source: &str,
    aumid: Option<&str>,
    hwnd_fallback: Option<isize>,
    size: i32,
) -> Option<IconPixels> {
    // Step A: explicit `,index` resource or `.ico` file (e.g., PWAs, shell32.dll,-16739)
    let raw_source = source.trim();
    if let Some((res_path, idx)) = parse_icon_resource_index(raw_source) {
        let expanded = expand_shell_icon_path(res_path);
        if let Some(px) = extract_via_extract_icon_ex(&expanded, idx, size) {
            return Some(px);
        }
    }
    let source_clean = raw_source.trim_matches('"');
    let source_is_ico = source_clean.to_ascii_lowercase().ends_with(".ico");
    if source_is_ico {
        let expanded = expand_shell_icon_path(source_clean);
        if let Some(px) = extract_via_shell_item(&expanded, size)
            .or_else(|| load_ico_file_pixels(&expanded, size))
            .or_else(|| {
                let size_flag = if size >= 24 { SHGFI_LARGEICON } else { SHGFI_SMALLICON };
                query_shfi_pixels(&expanded, FILE_ATTRIBUTE_NORMAL, SHGFI_ICON | size_flag)
            })
        {
            return Some(px);
        }
    }

    // Step B: UWP / MSIX / Windows 11 system apps via shell:AppsFolder\<AUMID>
    if let Some(id) = aumid.map(str::trim).filter(|s| !s.is_empty() && s.contains('!')) {
        if let Some(px) = extract_via_shell_item(&format!("shell:AppsFolder\\{id}"), size) {
            return Some(px);
        }
    }

    // Step C: Live HWND HICON
    if let Some(h_raw) = hwnd_fallback {
        let hwnd = HWND(h_raw as *mut _);
        if let Some(px) = extract_hwnd_hicon(hwnd) {
            return Some(px);
        }
    }

    // Step D: Source path extraction
    let expanded = expand_shell_icon_path(source);
    let trimmed = expanded.trim();
    if !trimmed.is_empty() {
        if let Some(px) = extract_via_shell_item(trimmed, size) {
            return Some(px);
        }
        let size_flag = if size >= 24 { SHGFI_LARGEICON } else { SHGFI_SMALLICON };
        if let Some(px) = query_shfi_pixels(trimmed, FILE_ATTRIBUTE_NORMAL, SHGFI_ICON | size_flag) {
            return Some(px);
        }
        let low_trimmed = trimmed.to_ascii_lowercase();
        if low_trimmed.ends_with(".exe") || low_trimmed.ends_with(".dll") {
            if let Some(px) = extract_via_extract_icon_ex(trimmed, 0, size) {
                return Some(px);
            }
        }
    }

    // Step E: Well-known system app AUMID fallback & non-`!` AUMID fallback
    if let Some(wk) = well_known_system_aumid(source).or_else(|| well_known_system_aumid(trimmed)) {
        if let Some(px) = extract_via_shell_item(&format!("shell:AppsFolder\\{wk}"), size) {
            return Some(px);
        }
    }
    if let Some(id) = aumid.map(str::trim).filter(|s| !s.is_empty() && !s.contains('!')) {
        if let Some(px) = extract_via_shell_item(&format!("shell:AppsFolder\\{id}"), size) {
            return Some(px);
        }
    }

    None
}

fn extract_hwnd_hicon(hwnd: HWND) -> Option<IconPixels> {
    unsafe {
        for icon_type in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
            let mut res: usize = 0;
            let ok = SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(icon_type as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                80,
                Some(&mut res),
            );
            if ok.0 != 0 && res != 0 {
                if let Ok(copy) = CopyIcon(HICON(res as *mut _)) {
                    let px = hicon_to_pbgra(copy);
                    let _ = DestroyIcon(copy);
                    if px.is_some() {
                        return px;
                    }
                }
            }
        }

        for idx in [GCLP_HICON, GCLP_HICONSM] {
            let raw = GetClassLongPtrW(hwnd, idx);
            if raw != 0 {
                if let Ok(copy) = CopyIcon(HICON(raw as *mut _)) {
                    let px = hicon_to_pbgra(copy);
                    let _ = DestroyIcon(copy);
                    if px.is_some() {
                        return px;
                    }
                }
            }
        }
    }
    None
}

fn extract_via_shell_item(path: &str, size: i32) -> Option<IconPixels> {
    let wide = to_wide(path);
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
        let sz = SIZE { cx: size, cy: size };
        // First try ICONONLY; if unavailable or blank (common for MSIX/Store/System apps),
        // retry without ICONONLY so Shell can return the packaged tile/logo bitmap.
        for flags in [SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK, SIIGBF_BIGGERSIZEOK] {
            if let Ok(hbitmap) = factory.GetImage(sz, flags) {
                let px = hbitmap_to_pbgra(hbitmap);
                let _ = DeleteObject(hbitmap);
                if px.is_some() {
                    return px;
                }
            }
        }
        None
    }
}

fn query_shfi_pixels(
    target: &str,
    attr: windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES,
    flags: windows::Win32::UI::Shell::SHGFI_FLAGS,
) -> Option<IconPixels> {
    let mut shfi = SHFILEINFOW::default();
    let wide = to_wide(target);
    let res = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            attr,
            Some(&mut shfi),
            size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    if res != 0 && !shfi.hIcon.is_invalid() {
        let px = unsafe { hicon_to_pbgra(shfi.hIcon) };
        unsafe {
            let _ = DestroyIcon(shfi.hIcon);
        }
        px
    } else {
        None
    }
}

unsafe fn hicon_to_pbgra(hicon: HICON) -> Option<IconPixels> {
    let mut ii = ICONINFO::default();
    if GetIconInfo(hicon, &mut ii).is_err() {
        return None;
    }
    let res = if !ii.hbmColor.is_invalid() {
        hbitmap_to_pbgra(ii.hbmColor)
    } else if !ii.hbmMask.is_invalid() {
        hbitmap_to_pbgra(ii.hbmMask)
    } else {
        None
    };
    if !ii.hbmColor.is_invalid() {
        let _ = DeleteObject(ii.hbmColor);
    }
    if !ii.hbmMask.is_invalid() {
        let _ = DeleteObject(ii.hbmMask);
    }
    res
}
