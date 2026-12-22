use rust_taskbar::config::{
    canonical_app_key, canonical_app_key_with_args, clean_icon_resource, parse_relaunch_command,
};
use rust_taskbar::model::{
    format_guid_braced, parse_virtual_desktop_ids, VirtualDesktopInfo, VirtualDesktopSnapshot,
    WindowEntry,
};
use std::collections::HashSet;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use windows::core::{GUID, PCSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{BOOL, CloseHandle, HANDLE, HWND, LPARAM, S_FALSE, S_OK, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::PropertiesSystem::{
    IPropertyStore, SHGetPropertyStoreForWindow, PROPERTYKEY,
};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongW,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    PostMessageW, RegisterShellHookWindow, SendNotifyMessageW, ShowWindow,
    EVENT_MAX, EVENT_MIN, EVENT_OBJECT_CREATE, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_SHOW,
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, GWL_EXSTYLE,
    GW_OWNER, SW_MINIMIZE, SW_RESTORE, SW_SHOW, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WM_CLOSE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

const EVENT_OBJECT_CLOAKED: u32 = 0x8017;
const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;

const PKEY_APPUSERMODEL_RELAUNCH_COMMAND: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 2,
};
const PKEY_APPUSERMODEL_RELAUNCH_ICON: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 3,
};
const PKEY_APPUSERMODEL_RELAUNCH_DISPLAY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 4,
};
const PKEY_APPUSERMODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

#[derive(Default)]
struct WindowAppProps {
    aumid: Option<String>,
    display_name: Option<String>,
    relaunch_cmd: Option<String>,
    relaunch_icon: Option<String>,
}

unsafe fn read_prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    let pv = store.GetValue(key).ok()?;
    let s = pv.to_string();
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

unsafe fn read_window_app_props(hwnd: HWND) -> WindowAppProps {
    let Ok(store) = SHGetPropertyStoreForWindow::<_, IPropertyStore>(hwnd) else {
        return WindowAppProps::default();
    };
    let aumid = read_prop_string(&store, &PKEY_APPUSERMODEL_ID);
    let display_name = read_prop_string(&store, &PKEY_APPUSERMODEL_RELAUNCH_DISPLAY_NAME)
        .filter(|s| !s.starts_with('@'));
    let relaunch_cmd = read_prop_string(&store, &PKEY_APPUSERMODEL_RELAUNCH_COMMAND);
    let relaunch_icon =
        read_prop_string(&store, &PKEY_APPUSERMODEL_RELAUNCH_ICON).and_then(|s| clean_icon_resource(&s));
    WindowAppProps {
        aumid,
        display_name,
        relaunch_cmd,
        relaunch_icon,
    }
}

static NOTIFY_HWND_RAW: AtomicIsize = AtomicIsize::new(0);
static NOTIFY_MSG_ID: AtomicU32 = AtomicU32::new(0);
static NATIVE_TRAY_MSG_ID: AtomicU32 = AtomicU32::new(0);
static FULLSCREEN_MSG_ID: AtomicU32 = AtomicU32::new(0);
static DIRTY_PENDING: AtomicBool = AtomicBool::new(false);
static NATIVE_TRAY_PENDING: AtomicBool = AtomicBool::new(false);
static FULLSCREEN_PENDING: AtomicBool = AtomicBool::new(false);

pub fn clear_dirty_flag() {
    DIRTY_PENDING.store(false, Ordering::SeqCst);
}

#[allow(dead_code)]
pub fn clear_fullscreen_flag() {
    FULLSCREEN_PENDING.store(false, Ordering::SeqCst);
}

#[allow(dead_code)]
pub fn clear_native_tray_flag() {
    NATIVE_TRAY_PENDING.store(false, Ordering::SeqCst);
}

fn is_native_tray_class(cls: &str) -> bool {
    matches!(
        cls,
        "Shell_TrayWnd" | "System_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != 0 || hwnd.0.is_null() {
        return;
    }
    let notify_hwnd_raw = NOTIFY_HWND_RAW.load(Ordering::Acquire);
    if notify_hwnd_raw == 0 {
        return;
    }
    let notify_hwnd = HWND(notify_hwnd_raw as *mut _);

    if event == EVENT_OBJECT_LOCATIONCHANGE {
        if hwnd == GetForegroundWindow() {
            let fullscreen_msg = FULLSCREEN_MSG_ID.load(Ordering::Acquire);
            if fullscreen_msg != 0 && !FULLSCREEN_PENDING.swap(true, Ordering::SeqCst) {
                let _ = PostMessageW(notify_hwnd, fullscreen_msg, WPARAM(0), LPARAM(0));
            }
        }
        return;
    }

    if event == EVENT_OBJECT_SHOW {
        let native_tray_msg = NATIVE_TRAY_MSG_ID.load(Ordering::Acquire);
        if native_tray_msg != 0 {
            let mut cls_buf = [0u16; 64];
            let clen = GetClassNameW(hwnd, &mut cls_buf);
            let cls = String::from_utf16_lossy(&cls_buf[..clen.max(0) as usize]);
            if is_native_tray_class(&cls) && !NATIVE_TRAY_PENDING.swap(true, Ordering::SeqCst) {
                let _ = PostMessageW(notify_hwnd, native_tray_msg, WPARAM(0), LPARAM(0));
            }
        }
    }

    if event == EVENT_SYSTEM_FOREGROUND {
        let fullscreen_msg = FULLSCREEN_MSG_ID.load(Ordering::Acquire);
        if fullscreen_msg != 0 && !FULLSCREEN_PENDING.swap(true, Ordering::SeqCst) {
            let _ = PostMessageW(notify_hwnd, fullscreen_msg, WPARAM(0), LPARAM(0));
        }
    }

    let relevant = matches!(
        event,
        EVENT_SYSTEM_FOREGROUND
            | EVENT_OBJECT_CREATE
            | EVENT_OBJECT_DESTROY
            | EVENT_OBJECT_SHOW
            | EVENT_OBJECT_HIDE
            | EVENT_OBJECT_NAMECHANGE
            | EVENT_SYSTEM_MINIMIZESTART
            | EVENT_SYSTEM_MINIMIZEEND
            | EVENT_OBJECT_CLOAKED
            | EVENT_OBJECT_UNCLOAKED
    );
    if !relevant {
        return;
    }
    let notify_msg = NOTIFY_MSG_ID.load(Ordering::Acquire);
    if notify_msg != 0 && !DIRTY_PENDING.swap(true, Ordering::SeqCst) {
        let _ = PostMessageW(notify_hwnd, notify_msg, WPARAM(0), LPARAM(0));
    }
}

pub struct WinEventWatcher {
    hook: HWINEVENTHOOK,
}

impl WinEventWatcher {
    pub fn start_with_events(
        notify_hwnd: HWND,
        notify_msg: u32,
        native_tray_msg: u32,
        fullscreen_msg: u32,
    ) -> Self {
        NOTIFY_MSG_ID.store(notify_msg, Ordering::Release);
        NATIVE_TRAY_MSG_ID.store(native_tray_msg, Ordering::Release);
        FULLSCREEN_MSG_ID.store(fullscreen_msg, Ordering::Release);
        DIRTY_PENDING.store(false, Ordering::SeqCst);
        NATIVE_TRAY_PENDING.store(false, Ordering::SeqCst);
        FULLSCREEN_PENDING.store(false, Ordering::SeqCst);
        NOTIFY_HWND_RAW.store(notify_hwnd.0 as isize, Ordering::Release);
        unsafe {
            let _ = RegisterShellHookWindow(notify_hwnd);
            let hook = SetWinEventHook(
                EVENT_MIN,
                EVENT_MAX,
                None,
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            Self { hook }
        }
    }
}

impl Drop for WinEventWatcher {
    fn drop(&mut self) {
        unsafe {
            if !self.hook.is_invalid() {
                let _ = UnhookWinEvent(self.hook);
            }
        }
        NOTIFY_HWND_RAW.store(0, Ordering::Release);
        NOTIFY_MSG_ID.store(0, Ordering::Release);
        NATIVE_TRAY_MSG_ID.store(0, Ordering::Release);
        FULLSCREEN_MSG_ID.store(0, Ordering::Release);
        DIRTY_PENDING.store(false, Ordering::SeqCst);
        NATIVE_TRAY_PENDING.store(false, Ordering::SeqCst);
        FULLSCREEN_PENDING.store(false, Ordering::SeqCst);
    }
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn query_process_aumid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    type GetAumidFn = unsafe extern "system" fn(HANDLE, *mut u32, *mut u16) -> i32;
    unsafe {
        let k32: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        let hmod = GetModuleHandleW(PCWSTR(k32.as_ptr())).ok()?;
        let proc_addr = GetProcAddress(hmod, PCSTR(b"GetApplicationUserModelId\0".as_ptr()))?;
        let get_aumid: GetAumidFn = std::mem::transmute(proc_addr);

        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let handle = OwnedHandle(raw);
        let mut buf = [0u16; 260];
        let mut len = buf.len() as u32;
        let rc = get_aumid(handle.0, &mut len, buf.as_mut_ptr());
        if rc == 0 && len > 1 {
            let s = String::from_utf16_lossy(&buf[..(len as usize - 1)]);
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        None
    }
}

fn lookup_exe_name_by_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let _guard = OwnedHandle(snap);
        let mut pe = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..std::mem::zeroed()
        };
        if Process32FirstW(_guard.0, &mut pe).is_err() {
            return None;
        }
        loop {
            if pe.th32ProcessID == pid {
                let end = pe
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.szExeFile.len());
                let name = String::from_utf16_lossy(&pe.szExeFile[..end]);
                let trimmed = name.trim();
                return if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
            }
            if Process32NextW(_guard.0, &mut pe).is_err() {
                break;
            }
        }
        None
    }
}

fn query_process_exe(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    unsafe {
        if let Ok(raw) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let handle = OwnedHandle(raw);
            let mut buf = [0u16; 520];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                handle.0,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            if ok && len > 0 {
                return String::from_utf16_lossy(&buf[..len as usize]);
            }
        }
    }
    // Elevated/admin processes (Taskmgr, regedit, mmc, etc.) reject OpenProcess
    // from a non-admin taskbar; Toolhelp32 still exposes their exe filename.
    lookup_exe_name_by_pid(pid).unwrap_or_default()
}

struct UwpChildCtx {
    host_pid: u32,
    found: Option<(u32, String)>,
}

unsafe extern "system" fn uwp_child_cb(child: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut UwpChildCtx);
    let mut child_pid = 0u32;
    GetWindowThreadProcessId(child, Some(&mut child_pid));
    if child_pid == 0 || child_pid == ctx.host_pid {
        return BOOL(1);
    }
    let mut cls_buf = [0u16; 64];
    let clen = GetClassNameW(child, &mut cls_buf);
    let cls = String::from_utf16_lossy(&cls_buf[..clen.max(0) as usize]);
    if cls == "Windows.UI.Core.CoreWindow" {
        let exe = query_process_exe(child_pid);
        if !exe.is_empty() {
            ctx.found = Some((child_pid, exe));
            return BOOL(0);
        }
    }
    BOOL(1)
}

fn resolve_uwp_child_exe(hwnd: HWND, host_pid: u32) -> Option<(u32, String)> {
    let mut ctx = UwpChildCtx {
        host_pid,
        found: None,
    };
    unsafe {
        let _ = EnumChildWindows(hwnd, Some(uwp_child_cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.found
}

struct ComInitGuard {
    should_uninit: bool,
}

impl ComInitGuard {
    fn init_sta() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let should_uninit = hr == S_OK || hr == S_FALSE;
        Self { should_uninit }
    }
}

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

#[inline]
fn guid_to_bytes(g: GUID) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[0..4].copy_from_slice(&g.data1.to_le_bytes());
    b[4..6].copy_from_slice(&g.data2.to_le_bytes());
    b[6..8].copy_from_slice(&g.data3.to_le_bytes());
    b[8..16].copy_from_slice(&g.data4);
    b
}

#[inline]
fn bytes_to_guid(b: [u8; 16]) -> GUID {
    GUID {
        data1: u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        data2: u16::from_le_bytes([b[4], b[5]]),
        data3: u16::from_le_bytes([b[6], b[7]]),
        data4: [b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]],
    }
}

const VD_REG_ROOT: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops";

pub fn query_virtual_desktops() -> VirtualDesktopSnapshot {
    let ids = crate::win_util::read_hkcu_binary(VD_REG_ROOT, "VirtualDesktopIDs")
        .map(|b| parse_virtual_desktop_ids(&b))
        .unwrap_or_default();
    let cur_bytes = crate::win_util::read_hkcu_binary(VD_REG_ROOT, "CurrentVirtualDesktop")
        .and_then(|b| {
            if b.len() == 16 {
                let mut arr = [0u8; 16];
                arr.copy_from_slice(&b);
                Some(arr)
            } else {
                None
            }
        });

    if ids.is_empty() {
        return VirtualDesktopSnapshot {
            desktops: vec![VirtualDesktopInfo {
                id: cur_bytes.unwrap_or([0u8; 16]),
                index: 0,
                name: "Desktop 1".to_string(),
                is_current: true,
                window_count: 0,
            }],
            current_idx: 0,
        };
    }

    let mut current_idx = 0usize;
    let mut desktops = Vec::with_capacity(ids.len());
    for (index, id) in ids.into_iter().enumerate() {
        let is_current = cur_bytes == Some(id);
        if is_current {
            current_idx = index;
        }
        let guid_str = format_guid_braced(&id);
        let subkey = format!("{VD_REG_ROOT}\\Desktops\\{guid_str}");
        let name = crate::win_util::read_hkcu_string(&subkey, "Name")
            .unwrap_or_else(|| format!("Desktop {}", index + 1));
        desktops.push(VirtualDesktopInfo {
            id,
            index,
            name,
            is_current,
            window_count: 0,
        });
    }
    if cur_bytes.is_none() || !desktops.iter().any(|d| d.is_current) {
        if let Some(first) = desktops.first_mut() {
            first.is_current = true;
            current_idx = 0;
        }
    }
    VirtualDesktopSnapshot {
        desktops,
        current_idx,
    }
}

pub fn move_window_to_desktop(hwnd_raw: isize, target_desktop_id: [u8; 16]) -> bool {
    let _com = ComInitGuard::init_sta();
    unsafe {
        let Ok(vdm) = CoCreateInstance::<_, IVirtualDesktopManager>(
            &VirtualDesktopManager,
            None,
            CLSCTX_ALL,
        ) else {
            return false;
        };
        let guid = bytes_to_guid(target_desktop_id);
        vdm.MoveWindowToDesktop(HWND(hwnd_raw as *mut _), &guid).is_ok()
    }
}

pub fn switch_to_desktop_step(from_idx: usize, to_idx: usize) {
    let delta = to_idx as isize - from_idx as isize;
    if delta == 0 {
        return;
    }
    let vk: u16 = if delta > 0 { 0x27 } else { 0x25 }; // VK_RIGHT / VK_LEFT
    let steps = delta.unsigned_abs();
    if steps == 1 {
        crate::win_util::send_win_ctrl_key(vk);
    } else {
        std::thread::spawn(move || {
            for i in 0..steps {
                if i > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(45));
                }
                crate::win_util::send_win_ctrl_key(vk);
            }
        });
    }
}

pub fn create_new_desktop() {
    crate::win_util::send_win_ctrl_key(0x44); // 'D'
}

pub fn close_desktop_at(current_idx: usize, target_idx: usize) {
    std::thread::spawn(move || {
        let delta = target_idx as isize - current_idx as isize;
        if delta != 0 {
            let vk: u16 = if delta > 0 { 0x27 } else { 0x25 };
            let steps = delta.unsigned_abs();
            for i in 0..steps {
                if i > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(45));
                }
                crate::win_util::send_win_ctrl_key(vk);
            }
            std::thread::sleep(std::time::Duration::from_millis(110));
        }
        crate::win_util::send_win_ctrl_key(0x73); // VK_F4
    });
}

unsafe fn should_include_window(
    hwnd: HWND,
    own_pid: u32,
    include_other_desktops: bool,
) -> Option<(u32, String, String, u32)> {
    if !IsWindowVisible(hwnd).as_bool() {
        return None;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || pid == own_pid {
        return None;
    }

    let mut cloaked: u32 = 0;
    let _ = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut _ as *mut _,
        size_of::<u32>() as u32,
    );
    if !include_other_desktops && cloaked != 0 {
        return None;
    }
    if include_other_desktops && cloaked != 0 && cloaked != 2 {
        return None;
    }

    let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
        return None;
    }
    let has_appwindow = (ex_style & WS_EX_APPWINDOW.0) != 0;
    let owner = GetWindow(hwnd, GW_OWNER).unwrap_or_default();
    if !owner.0.is_null() && !has_appwindow {
        return None;
    }

    let mut cls_buf = [0u16; 96];
    let clen = GetClassNameW(hwnd, &mut cls_buf);
    let cls = String::from_utf16_lossy(&cls_buf[..clen.max(0) as usize]);
    if matches!(
        cls.as_str(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "System_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "Xaml_WindowedPopupClass"
    ) {
        return None;
    }

    let tlen = GetWindowTextLengthW(hwnd);
    if tlen <= 0 {
        return None;
    }
    let mut tbuf = vec![0u16; (tlen + 1) as usize];
    let got = GetWindowTextW(hwnd, &mut tbuf);
    if got <= 0 {
        return None;
    }
    let title = String::from_utf16_lossy(&tbuf[..got as usize])
        .trim()
        .to_string();
    if title.is_empty() {
        return None;
    }

    Some((pid, cls, title, cloaked))
}

struct EnumCtx<'a> {
    own_pid: u32,
    fg_hwnd: isize,
    flashing: HashSet<isize>,
    include_other_desktops: bool,
    vdm: Option<&'a IVirtualDesktopManager>,
    desktop_ids: &'a [[u8; 16]],
    current_desktop_id: Option<[u8; 16]>,
    entries: Vec<WindowEntry>,
}

unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumCtx<'_>);
    if let Some((mut pid, cls, title, cloaked)) =
        should_include_window(hwnd, ctx.own_pid, ctx.include_other_desktops)
    {
        let mut desktop_id: Option<[u8; 16]> = None;
        if ctx.include_other_desktops {
            if let Some(vdm) = ctx.vdm {
                if let Ok(g) = vdm.GetWindowDesktopId(hwnd) {
                    let b = guid_to_bytes(g);
                    if b != [0u8; 16] {
                        desktop_id = Some(b);
                    }
                }
            }
            if cloaked != 0 {
                // Only keep shell-cloaked windows that belong to a real virtual desktop.
                let valid = desktop_id
                    .map(|id| ctx.desktop_ids.contains(&id))
                    .unwrap_or(false);
                if !valid {
                    return BOOL(1);
                }
            } else if desktop_id.is_none() {
                desktop_id = ctx.current_desktop_id;
            }
        }

        let mut exe_path = query_process_exe(pid);
        let mut props = read_window_app_props(hwnd);
        let relaunch_args = props
            .relaunch_cmd
            .as_deref()
            .and_then(parse_relaunch_command)
            .map(|(_, args)| args)
            .unwrap_or_default();
        let mut app_key =
            canonical_app_key_with_args(&exe_path, &relaunch_args, props.aumid.as_deref());
        if cls == "ApplicationFrameWindow" {
            let resolved = resolve_uwp_child_exe(hwnd, pid).and_then(|(child_pid, child_exe)| {
                let key = canonical_app_key(&child_exe, None);
                if !key.is_empty() && key != "uwp-frame" {
                    Some((child_pid, child_exe, key))
                } else {
                    None
                }
            });
            if let Some((child_pid, child_exe, child_key)) = resolved {
                if props.aumid.is_none() {
                    props.aumid = query_process_aumid(child_pid);
                }
                let enriched_key = canonical_app_key_with_args(
                    &child_exe,
                    &relaunch_args,
                    props.aumid.as_deref(),
                );
                pid = child_pid;
                exe_path = child_exe;
                app_key = if !enriched_key.is_empty() && enriched_key != "uwp-frame" {
                    enriched_key
                } else {
                    child_key
                };
            } else {
                let low_title = title.to_ascii_lowercase();
                if low_title.contains("settings") {
                    app_key = "settings".to_string();
                    if props.aumid.is_none() {
                        props.aumid = Some(
                            "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"
                                .to_string(),
                        );
                    }
                } else if low_title.contains("terminal") {
                    app_key = "wt".to_string();
                    if props.aumid.is_none() {
                        props.aumid =
                            Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".to_string());
                    }
                } else {
                    app_key = format!("uwp:{low_title}");
                }
            }
        } else if props.aumid.is_none() {
            props.aumid = query_process_aumid(pid);
        }
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let hwnd_raw = hwnd.0 as isize;
        ctx.entries.push(WindowEntry {
            hwnd: hwnd_raw,
            pid,
            title,
            exe_path,
            app_key,
            aumid: props.aumid,
            display_name: props.display_name,
            relaunch_cmd: props.relaunch_cmd,
            relaunch_icon: props.relaunch_icon,
            is_minimized: IsIconic(hwnd).as_bool(),
            is_active: hwnd_raw == ctx.fg_hwnd,
            is_flashing: ctx.flashing.contains(&hwnd_raw),
            monitor_id: hmon.0 as isize,
            desktop_id,
        });
    }
    BOOL(1)
}

pub fn enumerate_taskbar_windows(
    own_pid: u32,
    flashing: &HashSet<isize>,
) -> Vec<WindowEntry> {
    let fg = unsafe { GetForegroundWindow().0 as isize };
    let mut ctx = EnumCtx {
        own_pid,
        fg_hwnd: fg,
        flashing: flashing.clone(),
        include_other_desktops: false,
        vdm: None,
        desktop_ids: &[],
        current_desktop_id: None,
        entries: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.entries
}

pub fn enumerate_all_desktop_windows(
    own_pid: u32,
    flashing: &HashSet<isize>,
    desktop_ids: &[[u8; 16]],
    current_desktop_id: [u8; 16],
) -> Vec<WindowEntry> {
    let _com = ComInitGuard::init_sta();
    let vdm: Option<IVirtualDesktopManager> = unsafe {
        CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok()
    };
    let fg = unsafe { GetForegroundWindow().0 as isize };
    let mut ctx = EnumCtx {
        own_pid,
        fg_hwnd: fg,
        flashing: flashing.clone(),
        include_other_desktops: true,
        vdm: vdm.as_ref(),
        desktop_ids,
        current_desktop_id: Some(current_desktop_id),
        entries: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.entries
}

pub fn activate_or_toggle_window(
    hwnd_raw: isize,
    toggle_minimize_if_active: bool,
    was_active: bool,
) {
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return;
        }
        let fg = GetForegroundWindow();
        if toggle_minimize_if_active
            && !IsIconic(hwnd).as_bool()
            && (was_active || fg.0 == hwnd.0)
        {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
            return;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        crate::win_util::force_foreground(hwnd);
    }
}

pub fn close_window(hwnd_raw: isize) {
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        let _ = SendNotifyMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

pub fn toggle_show_desktop(windows: &[WindowEntry], show_desktop_active: &mut bool) {
    let mut any_visible = false;
    for w in windows {
        let hwnd = HWND(w.hwnd as *mut _);
        unsafe {
            if IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                any_visible = true;
                break;
            }
        }
    }

    if any_visible {
        for w in windows {
            let hwnd = HWND(w.hwnd as *mut _);
            unsafe {
                if !IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                }
            }
        }
        *show_desktop_active = true;
    } else {
        for w in windows.iter().rev() {
            let hwnd = HWND(w.hwnd as *mut _);
            unsafe {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
            }
        }
        *show_desktop_active = false;
    }
}
