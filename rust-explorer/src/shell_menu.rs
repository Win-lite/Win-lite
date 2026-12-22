//! Real Windows Shell context menu (`IShellFolder::GetUIObjectOf` -> `IContextMenu`).

use crate::fs_win::to_wide;
use rust_explorer::nav::strip_extended_length_prefix;
use std::cell::RefCell;
use std::mem::size_of;
use windows::core::{Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    IContextMenu, IContextMenu2, IContextMenu3, IShellFolder, SHBindToParent, SHGetDesktopFolder,
    SHParseDisplayName, CMF_EXPLORE, CMF_EXTENDEDVERBS, CMF_NORMAL, CMIC_MASK_CONTROL_DOWN,
    CMIC_MASK_PTINVOKE, CMIC_MASK_SHIFT_DOWN, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX,
    SEE_MASK_UNICODE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, GetCursorPos, SetForegroundWindow, TrackPopupMenuEx, HMENU,
    SW_SHOWNORMAL, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN, WM_DRAWITEM,
    WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR,
};

const CMD_FIRST: u32 = 1;
const CMD_LAST: u32 = 0x7FFF;

thread_local! {
    static ACTIVE_ICM2: RefCell<Option<IContextMenu2>> = const { RefCell::new(None) };
    static ACTIVE_ICM3: RefCell<Option<IContextMenu3>> = const { RefCell::new(None) };
}

struct OwnedPidlList(Vec<*mut ITEMIDLIST>);

impl Drop for OwnedPidlList {
    fn drop(&mut self) {
        for pidl in self.0.drain(..) {
            if !pidl.is_null() {
                unsafe {
                    CoTaskMemFree(Some(pidl as *const _));
                }
            }
        }
    }
}

struct OwnedMenu(HMENU);

impl Drop for OwnedMenu {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DestroyMenu(self.0);
            }
        }
    }
}

struct ActiveMenuGuard;

impl ActiveMenuGuard {
    fn install(cm: &IContextMenu) -> Self {
        let icm2 = cm.cast::<IContextMenu2>().ok();
        let icm3 = cm.cast::<IContextMenu3>().ok();
        ACTIVE_ICM2.with(|cell| *cell.borrow_mut() = icm2);
        ACTIVE_ICM3.with(|cell| *cell.borrow_mut() = icm3);
        Self
    }
}

impl Drop for ActiveMenuGuard {
    fn drop(&mut self) {
        ACTIVE_ICM2.with(|cell| *cell.borrow_mut() = None);
        ACTIVE_ICM3.with(|cell| *cell.borrow_mut() = None);
    }
}

fn key_down(vk: i32) -> bool {
    unsafe { (GetKeyState(vk) as u16 & 0x8000) != 0 }
}

/// Forwards owner-draw and submenu initialization messages to the active `IContextMenu2`/`3`.
pub fn handle_menu_msg(msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => {}
        _ => return None,
    }

    let icm3 = ACTIVE_ICM3.with(|cell| cell.borrow().clone());
    if let Some(icm3) = icm3 {
        let mut lres = LRESULT(0);
        let ok = unsafe { icm3.HandleMenuMsg2(msg, wparam, lparam, Some(&mut lres)).is_ok() };
        if ok {
            return Some(match msg {
                WM_DRAWITEM | WM_MEASUREITEM => LRESULT(1),
                WM_MENUCHAR => lres,
                _ => LRESULT(0),
            });
        }
    }

    let icm2 = ACTIVE_ICM2.with(|cell| cell.borrow().clone());
    if let Some(icm2) = icm2 {
        let ok = unsafe { icm2.HandleMenuMsg(msg, wparam, lparam).is_ok() };
        if ok {
            return Some(match msg {
                WM_DRAWITEM | WM_MEASUREITEM => LRESULT(1),
                _ => LRESULT(0),
            });
        }
    }

    None
}

unsafe fn build_items_context_menu(
    hwnd: HWND,
    selected_paths: &[String],
) -> Option<(IContextMenu, OwnedPidlList)> {
    let first_clean = strip_extended_length_prefix(&selected_paths[0]);
    let first_w = to_wide(&first_clean);
    let mut first_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    if SHParseDisplayName(PCWSTR(first_w.as_ptr()), None, &mut first_pidl, 0, None).is_err()
        || first_pidl.is_null()
    {
        return None;
    }

    let mut owned = OwnedPidlList(vec![first_pidl]);
    let mut first_child: *mut ITEMIDLIST = std::ptr::null_mut();
    let parent_folder: IShellFolder =
        SHBindToParent(first_pidl, Some(&mut first_child)).ok()?;
    if first_child.is_null() {
        return None;
    }

    let mut child_ptrs: Vec<*const ITEMIDLIST> = Vec::with_capacity(selected_paths.len());
    child_ptrs.push(first_child as *const ITEMIDLIST);

    for path in selected_paths.iter().skip(1) {
        let clean = strip_extended_length_prefix(path);
        let w = to_wide(&clean);
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        if SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut pidl, 0, None).is_ok()
            && !pidl.is_null()
        {
            owned.0.push(pidl);
            let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
            if SHBindToParent::<IShellFolder>(pidl, Some(&mut child)).is_ok() && !child.is_null() {
                child_ptrs.push(child as *const ITEMIDLIST);
            }
        }
    }

    let cm: IContextMenu = parent_folder
        .GetUIObjectOf(hwnd, &child_ptrs, None)
        .ok()?;
    Some((cm, owned))
}

unsafe fn build_background_context_menu(
    hwnd: HWND,
    dir_path: &str,
) -> Option<(IContextMenu, OwnedPidlList)> {
    let dir_clean = strip_extended_length_prefix(dir_path);
    let dir_w = to_wide(&dir_clean);
    let mut dir_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    if SHParseDisplayName(PCWSTR(dir_w.as_ptr()), None, &mut dir_pidl, 0, None).is_err()
        || dir_pidl.is_null()
    {
        return None;
    }
    let owned = OwnedPidlList(vec![dir_pidl]);
    let desktop = SHGetDesktopFolder().ok()?;
    let folder: IShellFolder = desktop.BindToObject(dir_pidl as *const _, None).ok()?;
    if let Ok(cm) = folder.CreateViewObject::<_, IContextMenu>(hwnd) {
        return Some((cm, owned));
    }

    let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
    let parent: IShellFolder = SHBindToParent(dir_pidl, Some(&mut child)).ok()?;
    if child.is_null() {
        return None;
    }
    let ptrs = [child as *const ITEMIDLIST];
    let cm: IContextMenu = parent.GetUIObjectOf(hwnd, &ptrs, None).ok()?;
    Some((cm, owned))
}

/// Displays the native Windows Shell context menu for `selected_paths` (or `dir_path` background).
/// Must be called on the UI thread WITHOUT holding `STATE.lock()`.
/// Returns `true` if a shell command was invoked.
pub fn show_shell_context_menu(
    hwnd: HWND,
    selected_paths: &[String],
    dir_path: Option<&str>,
    screen_pt: Option<POINT>,
) -> bool {
    unsafe {
        let shift = key_down(VK_SHIFT.0 as i32);
        let ctrl = key_down(VK_CONTROL.0 as i32);

        let Some((cm, _owned_pidls)) = (if !selected_paths.is_empty() {
            build_items_context_menu(hwnd, selected_paths)
        } else if let Some(dir) = dir_path {
            build_background_context_menu(hwnd, dir)
        } else {
            None
        }) else {
            return false;
        };

        let Ok(raw_menu) = CreatePopupMenu() else {
            return false;
        };
        let menu = OwnedMenu(raw_menu);

        let mut flags = CMF_NORMAL | CMF_EXPLORE;
        if shift {
            flags |= CMF_EXTENDEDVERBS;
        }
        if cm
            .QueryContextMenu(menu.0, 0, CMD_FIRST, CMD_LAST, flags)
            .is_err()
        {
            return false;
        }

        let pt = if let Some(p) = screen_pt {
            p
        } else {
            let mut p = POINT { x: 0, y: 0 };
            let _ = GetCursorPos(&mut p);
            p
        };

        let _guard = ActiveMenuGuard::install(&cm);
        let _ = SetForegroundWindow(hwnd);
        let cmd_raw = TrackPopupMenuEx(
            menu.0,
            (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        );
        drop(_guard);

        let cmd = cmd_raw.0 as u32;
        if cmd < CMD_FIRST || cmd > CMD_LAST {
            return false;
        }

        let verb_offset = (cmd - CMD_FIRST) as usize;
        let dir_clean = dir_path.map(strip_extended_length_prefix);
        let dir_wide = dir_clean.as_deref().map(to_wide);
        let mut mask = SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE;
        if ctrl {
            mask |= CMIC_MASK_CONTROL_DOWN;
        }
        if shift {
            mask |= CMIC_MASK_SHIFT_DOWN;
        }

        let ici = CMINVOKECOMMANDINFOEX {
            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: mask,
            hwnd,
            lpVerb: PCSTR(verb_offset as *const u8),
            lpVerbW: PCWSTR(verb_offset as *const u16),
            lpDirectoryW: dir_wide
                .as_ref()
                .map(|w| PCWSTR(w.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            nShow: SW_SHOWNORMAL.0,
            ptInvoke: pt,
            ..Default::default()
        };

        cm.InvokeCommand(&ici as *const CMINVOKECOMMANDINFOEX as *const CMINVOKECOMMANDINFO)
            .is_ok()
    }
}
