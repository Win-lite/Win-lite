use crate::win_util::to_wide;
use std::mem::size_of;
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE,
    REG_VALUE_TYPE,
};

const PTP_REG_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\PrecisionTouchPad";
const PTP_VALUE_THREE_FINGER: &str = "ThreeFingerSlideEnabled";
const BACKUP_REG_KEY: &str = "Software\\WinLite\\TouchpadBackup";
const BACKUP_FLAG: &str = "BackedUp";
const BACKUP_EXISTED: &str = "Existed";
const BACKUP_ORIG: &str = "OrigValue";

fn read_hkcu_dword(subkey: &str, value_name: &str) -> Option<u32> {
    let sub_w = to_wide(subkey);
    let val_w = to_wide(value_name);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let mut data: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        let mut ty = REG_VALUE_TYPE(0);
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            Some(&mut ty),
            Some(&mut data as *mut _ as *mut u8),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok && ty == REG_DWORD {
            Some(data)
        } else {
            None
        }
    }
}

fn write_hkcu_dword(subkey: &str, value_name: &str, val: u32) -> bool {
    let sub_w = to_wide(subkey);
    let val_w = to_wide(value_name);
    unsafe {
        let mut hkey = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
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
        let bytes = val.to_le_bytes();
        let ok = RegSetValueExW(hkey, PCWSTR(val_w.as_ptr()), 0, REG_DWORD, Some(&bytes)).is_ok();
        let _ = RegCloseKey(hkey);
        ok
    }
}

fn delete_hkcu_value(subkey: &str, value_name: &str) {
    let sub_w = to_wide(subkey);
    let val_w = to_wide(value_name);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
        .is_ok()
        {
            let _ = RegDeleteValueW(hkey, PCWSTR(val_w.as_ptr()));
            let _ = RegCloseKey(hkey);
        }
    }
}

/// Restores the original `ThreeFingerSlideEnabled` HKCU value if an earlier Win-Lite build
/// backed it up. Pure HKCU cleanup — never calls `SystemParametersInfoW` or broadcasts changes.
pub fn restore_native_three_finger_setting() {
    let backed_up = read_hkcu_dword(BACKUP_REG_KEY, BACKUP_FLAG).unwrap_or(0) == 1;
    if !backed_up {
        return;
    }
    let existed = read_hkcu_dword(BACKUP_REG_KEY, BACKUP_EXISTED).unwrap_or(0) == 1;
    if existed {
        let orig = read_hkcu_dword(BACKUP_REG_KEY, BACKUP_ORIG).unwrap_or(1);
        write_hkcu_dword(PTP_REG_KEY, PTP_VALUE_THREE_FINGER, orig);
    } else {
        delete_hkcu_value(PTP_REG_KEY, PTP_VALUE_THREE_FINGER);
    }
    write_hkcu_dword(BACKUP_REG_KEY, BACKUP_FLAG, 0);
}
