use crate::win_util::to_wide;
use rust_taskbar::config::TaskbarPosition;
use rust_taskbar::layout::{compute_docked_rects, RectI};
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::{
    SHAppBarMessage, SHQueryUserNotificationState, ABE_BOTTOM, ABE_TOP, ABM_NEW, ABM_QUERYPOS,
    ABM_REMOVE, ABM_SETPOS, APPBARDATA, QUNS_APP, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, ShowWindow, SystemParametersInfoW, SPIF_SENDCHANGE, SPI_SETWORKAREA,
    SW_HIDE, SW_SHOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

static NATIVE_HIDDEN: AtomicBool = AtomicBool::new(false);

fn find_native_taskbar_hwnds() -> Vec<HWND> {
    let mut hwnds = Vec::new();
    let own_pid = unsafe { GetCurrentProcessId() };
    unsafe {
        for cls in ["Shell_TrayWnd", "System_TrayWnd", "Shell_SecondaryTrayWnd"] {
            let cls_w = to_wide(cls);
            let mut prev = HWND::default();
            for _ in 0..16 {
                match FindWindowExW(None, prev, PCWSTR(cls_w.as_ptr()), PCWSTR::null()) {
                    Ok(h) if !h.0.is_null() => {
                        prev = h;
                        let mut pid = 0u32;
                        GetWindowThreadProcessId(h, Some(&mut pid));
                        if pid != own_pid && !hwnds.iter().any(|x: &HWND| x.0 == h.0) {
                            hwnds.push(h);
                        }
                    }
                    _ => break,
                }
            }
        }
    }
    hwnds
}

pub fn hide_native_taskbars() {
    NATIVE_HIDDEN.store(true, Ordering::SeqCst);
    for hwnd in find_native_taskbar_hwnds() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

/// Checks whether Explorer re-showed any native taskbar window and hides it again.
pub fn ensure_native_taskbars_hidden() {
    for hwnd in find_native_taskbar_hwnds() {
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
}

pub fn show_native_taskbars() {
    NATIVE_HIDDEN.store(false, Ordering::SeqCst);
    for hwnd in find_native_taskbar_hwnds() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
    }
}

/// Restores native Windows taskbars if they were hidden by this process (safe to call from panic/exit handlers).
pub fn ensure_native_taskbars_restored() {
    if NATIVE_HIDDEN.load(Ordering::SeqCst) {
        show_native_taskbars();
    }
}

/// Unconditionally restores native Windows taskbars (e.g. for `--restore-native`).
#[allow(dead_code)]
pub fn force_restore_native_taskbars() {
    show_native_taskbars();
}

pub struct NativeTaskbarGuard {
    active: bool,
}

impl NativeTaskbarGuard {
    pub fn new(hide: bool) -> Self {
        if hide {
            hide_native_taskbars();
        }
        Self { active: hide }
    }
}

impl Drop for NativeTaskbarGuard {
    fn drop(&mut self) {
        if self.active {
            show_native_taskbars();
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MonitorRect {
    pub rc_monitor: RECT,
    pub rc_work: RECT,
    pub is_primary: bool,
}

pub fn enumerate_monitors() -> Vec<MonitorRect> {
    unsafe extern "system" fn cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        data: LPARAM,
    ) -> windows::Win32::Foundation::BOOL {
        let list = &mut *(data.0 as *mut Vec<MonitorRect>);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            list.push(MonitorRect {
                rc_monitor: mi.rcMonitor,
                rc_work: mi.rcWork,
                is_primary: (mi.dwFlags & 1) != 0,
            });
        }
        windows::Win32::Foundation::BOOL(1)
    }

    let mut monitors = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(cb),
            LPARAM(&mut monitors as *mut _ as isize),
        );
    }
    monitors
}

fn rect_i_to_win(r: RectI) -> RECT {
    RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn rect_eq(a: RECT, b: RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

pub struct AppBarRegistration {
    hwnd: HWND,
    registered: bool,
    original_workareas: Vec<(RECT, RECT)>,
}

impl AppBarRegistration {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            registered: false,
            original_workareas: Vec::new(),
        }
    }

    fn record_original_workarea(&mut self, monitor_rect: RECT, work_rect: RECT) {
        if !self
            .original_workareas
            .iter()
            .any(|(m, _)| rect_eq(*m, monitor_rect))
        {
            self.original_workareas.push((monitor_rect, work_rect));
        }
    }

    /// Computes bar rect and reserves desktop work area on a secondary monitor without registering
    /// a second Win32 AppBar slot.
    #[allow(dead_code)]
    pub fn reserve_secondary_monitor_workarea(
        &mut self,
        mon: MonitorRect,
        pos: TaskbarPosition,
        bar_height: i32,
    ) -> RECT {
        let mon_i = RectI::new(
            mon.rc_monitor.left,
            mon.rc_monitor.top,
            mon.rc_monitor.right,
            mon.rc_monitor.bottom,
        );
        let (bar_i, work_i) = compute_docked_rects(mon_i, pos, bar_height);
        let bar_rc = rect_i_to_win(bar_i);
        let mut work_rc = rect_i_to_win(work_i);
        self.record_original_workarea(mon.rc_monitor, mon.rc_work);
        if !rect_eq(mon.rc_work, work_rc) {
            unsafe {
                let _ = SystemParametersInfoW(
                    SPI_SETWORKAREA,
                    0,
                    Some(&mut work_rc as *mut _ as *mut c_void),
                    SPIF_SENDCHANGE,
                );
            }
        }
        bar_rc
    }

    /// Computes bar rect and reserves desktop work area.
    /// When `hide_native` is true, avoids `SHAppBarMessage(ABM_NEW / ABM_SETPOS)` because the hidden
    /// native `Shell_TrayWnd` still owns the bottom AppBar slot in `explorer.exe` and causes
    /// `ABM_SETPOS` to collapse the docked height to 0.
    pub fn dock_on_monitor(
        &mut self,
        hide_native: bool,
        mon: MonitorRect,
        pos: TaskbarPosition,
        bar_height: i32,
        callback_msg: u32,
    ) -> RECT {
        let mon_i = RectI::new(
            mon.rc_monitor.left,
            mon.rc_monitor.top,
            mon.rc_monitor.right,
            mon.rc_monitor.bottom,
        );
        let (bar_i, work_i) = compute_docked_rects(mon_i, pos, bar_height);
        let bar_rc = rect_i_to_win(bar_i);
        let mut work_rc = rect_i_to_win(work_i);
        let desired_h = bar_i.height();

        if hide_native {
            unsafe {
                if self.registered {
                    let mut abd = APPBARDATA {
                        cbSize: size_of::<APPBARDATA>() as u32,
                        hWnd: self.hwnd,
                        ..Default::default()
                    };
                    let _ = SHAppBarMessage(ABM_REMOVE, &mut abd);
                    self.registered = false;
                }
                self.record_original_workarea(mon.rc_monitor, mon.rc_work);
                if !rect_eq(mon.rc_work, work_rc) {
                    let _ = SystemParametersInfoW(
                        SPI_SETWORKAREA,
                        0,
                        Some(&mut work_rc as *mut _ as *mut c_void),
                        SPIF_SENDCHANGE,
                    );
                }
            }
            return bar_rc;
        }

        let edge = match pos {
            TaskbarPosition::Bottom => ABE_BOTTOM,
            TaskbarPosition::Top => ABE_TOP,
        };

        unsafe {
            let mut abd = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: self.hwnd,
                uCallbackMessage: callback_msg,
                uEdge: edge,
                rc: bar_rc,
                lParam: LPARAM(0),
            };

            if !self.registered {
                let res = SHAppBarMessage(ABM_NEW, &mut abd);
                self.registered = res != 0;
            }

            if self.registered {
                let _ = SHAppBarMessage(ABM_QUERYPOS, &mut abd);
                match pos {
                    TaskbarPosition::Bottom => {
                        abd.rc.top = abd.rc.bottom - desired_h;
                    }
                    TaskbarPosition::Top => {
                        abd.rc.bottom = abd.rc.top + desired_h;
                    }
                }
                abd.rc.left = mon.rc_monitor.left;
                abd.rc.right = mon.rc_monitor.right;
                let _ = SHAppBarMessage(ABM_SETPOS, &mut abd);
                if abd.rc.bottom - abd.rc.top >= desired_h / 2 {
                    return abd.rc;
                }
            }

            self.record_original_workarea(mon.rc_monitor, mon.rc_work);
            let _ = SystemParametersInfoW(
                SPI_SETWORKAREA,
                0,
                Some(&mut work_rc as *mut _ as *mut c_void),
                SPIF_SENDCHANGE,
            );
        }

        bar_rc
    }

    pub fn unregister(&mut self) {
        unsafe {
            if self.registered {
                let mut abd = APPBARDATA {
                    cbSize: size_of::<APPBARDATA>() as u32,
                    hWnd: self.hwnd,
                    ..Default::default()
                };
                let _ = SHAppBarMessage(ABM_REMOVE, &mut abd);
                self.registered = false;
            }
            for (_, mut orig_work) in self.original_workareas.drain(..) {
                let _ = SystemParametersInfoW(
                    SPI_SETWORKAREA,
                    0,
                    Some(&mut orig_work as *mut _ as *mut c_void),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(SPIF_SENDCHANGE.0),
                );
            }
        }
    }
}

impl Drop for AppBarRegistration {
    fn drop(&mut self) {
        self.unregister();
    }
}

/// Returns `true` when Windows reports an exclusive Direct3D/Vulkan fullscreen presentation.
#[allow(dead_code)]
pub fn is_any_d3d_fullscreen() -> bool {
    matches!(
        unsafe { SHQueryUserNotificationState() },
        Ok(QUNS_RUNNING_D3D_FULL_SCREEN)
    )
}

/// Returns `true` when the foreground window covers the entire monitor (e.g. fullscreen game/video),
/// ignoring desktop shell surfaces (`Progman`, `WorkerW`, native trays) and our own process.
pub fn is_foreground_fullscreen_on_monitor(mon: RECT, own_pid: u32) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 || pid == own_pid {
            return false;
        }
        let mut cls_buf = [0u16; 64];
        let clen = GetClassNameW(fg, &mut cls_buf);
        let cls = String::from_utf16_lossy(&cls_buf[..clen.max(0) as usize]);
        if matches!(
            cls.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "System_TrayWnd"
                | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }

        // Only lower the bar on the monitor that actually hosts the foreground window.
        let hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() || !rect_eq(mi.rcMonitor, mon) {
            return false;
        }

        // Catch exclusive Direct3D/Vulkan fullscreen games including stretched non-native resolutions.
        if matches!(
            SHQueryUserNotificationState(),
            Ok(QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_APP)
        ) {
            return true;
        }

        // Use DWM extended frame bounds to exclude Windows 11's invisible 7px shadow frame so
        // ordinary maximized desktop windows never trigger false fullscreen hiding.
        let mut rc = RECT::default();
        let got_dwm = DwmGetWindowAttribute(
            fg,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rc as *mut _ as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .is_ok();
        if !got_dwm && GetWindowRect(fg, &mut rc).is_err() {
            return false;
        }
        rc.left <= mon.left + 1
            && rc.top <= mon.top + 1
            && rc.right >= mon.right - 1
            && rc.bottom >= mon.bottom - 1
    }
}
