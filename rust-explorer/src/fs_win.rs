use parking_lot::Mutex;
pub use rust_explorer::model::IconPixels;
use rust_explorer::model::{
    format_unix_timestamp, friendly_type_label, DriveInfo, FileEntry,
};
use rust_explorer::nav::{
    is_same_parent, is_self_or_descendant, is_wsl_root, maybe_extended_path, same_drive,
    strip_extended_length_prefix, wsl_root_prefix,
};
use rust_explorer::preview::win::{extract_shell_item_image, hbitmap_to_pbgra};
use rust_explorer::preview::BoundedLruCache;
use rust_explorer::undo::win::{
    com_copy_or_move_pairs, com_delete_paths, com_new_folder, com_rename_item,
};
use rust_explorer::undo::UndoRecord;
use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::{c_void, OsStr};
use std::fs;
use std::mem::{size_of, transmute, zeroed};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::ptr::copy_nonoverlapping;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, OnceLock};
use std::time::UNIX_EPOCH;
use windows::core::{implement, PCSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, ERROR_NO_MORE_ITEMS,
    HANDLE, HGLOBAL, HWND, LPARAM, POINT, POINTL, S_FALSE, S_OK, WPARAM,
};
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetLogicalDrives, GetVolumeInformationW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, IDataObject, COINIT_APARTMENTTHREADED,
    DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData, COPYDATASTRUCT,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{
    DoDragDrop, OleInitialize, OleUninitialize, RegisterDragDrop, ReleaseStgMedium,
    RevokeDragDrop, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE,
    DROPEFFECT_NONE, IDropSource, IDropSource_Impl, IDropTarget, IDropTarget_Impl,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_ENUMERATE_SUB_KEYS, KEY_QUERY_VALUE, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    DragQueryFileW, IShellFolder, SHBindToParent, SHCreateDataObject, SHGetFileInfoW,
    SHParseDisplayName, ShellExecuteExW, ShellExecuteW, DROPFILES, HDROP, SEE_MASK_INVOKEIDLIST,
    SHELLEXECUTEINFOW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SMALLICON,
    SHGFI_USEFILEATTRIBUTES, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, DestroyIcon, FindWindowW, GetIconInfo, LoadIconW, LoadImageW,
    PostMessageW, SendMessageW, ASFW_ANY, HICON, ICONINFO, IDI_APPLICATION, IMAGE_ICON,
    LR_DEFAULTCOLOR, SW_SHOWNORMAL, WM_APP, WM_COPYDATA,
};

const CF_UNICODETEXT_ID: u32 = 13;

pub const WM_EXPLORER_DROP: u32 = WM_APP + 10;
pub const WM_EXPLORER_DRAG_OVER: u32 = WM_APP + 11;
pub const WM_EXPLORER_DRAG_LEAVE: u32 = WM_APP + 12;
pub const WM_EXPLORER_ICON_READY: u32 = WM_APP + 13;
pub const WM_EXPLORER_OP_DONE: u32 = WM_APP + 14;

pub struct DropPayload {
    pub files: Vec<String>,
    pub screen_x: i32,
    pub screen_y: i32,
    pub ctrl_held: bool,
    pub shift_held: bool,
}

pub struct OpDonePayload {
    pub status_note: String,
    pub select_path: Option<String>,
    pub enter_rename: bool,
    pub undo_records: Vec<UndoRecord>,
}

pub fn load_embedded_icon(size: i32) -> HICON {
    unsafe {
        if let Ok(hinst) = GetModuleHandleW(PCWSTR::null()) {
            if let Ok(h) = LoadImageW(
                hinst,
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
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

pub use win_lite_core::win_util::{get_memory_usage_mb, to_wide, trim_working_set};

#[repr(C)]
struct TimeZoneInformation {
    bias: i32,
    standard_name: [u16; 32],
    standard_date: [u16; 8],
    standard_bias: i32,
    daylight_name: [u16; 32],
    daylight_date: [u16; 8],
    daylight_bias: i32,
}

type FnGetTimeZoneInformation = unsafe extern "system" fn(*mut TimeZoneInformation) -> u32;

static TZ_FN: OnceLock<Option<FnGetTimeZoneInformation>> = OnceLock::new();

pub fn local_utc_offset_secs() -> i64 {
    let fn_opt = *TZ_FN.get_or_init(|| unsafe {
        let k32_w = to_wide("kernel32.dll");
        let Ok(hmod) = GetModuleHandleW(PCWSTR(k32_w.as_ptr())) else {
            return None;
        };
        GetProcAddress(hmod, PCSTR(b"GetTimeZoneInformation\0".as_ptr()))
            .map(|f| transmute::<_, FnGetTimeZoneInformation>(f))
    });
    let Some(get_tz) = fn_opt else {
        return 0;
    };
    unsafe {
        let mut tzi: TimeZoneInformation = zeroed();
        let mode = get_tz(&mut tzi);
        if mode == u32::MAX {
            return 0;
        }
        let extra = match mode {
            1 => tzi.standard_bias,
            2 => tzi.daylight_bias,
            _ => 0,
        };
        -((tzi.bias + extra) as i64) * 60
    }
}

/// Enumerates mounted Windows logical drives with volume labels and free/total byte counts.
pub fn enumerate_drives() -> Vec<DriveInfo> {
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for bit in 0..26u32 {
        if (mask & (1 << bit)) == 0 {
            continue;
        }
        let letter = (b'A' + bit as u8) as char;
        let root = format!("{letter}:\\");
        let root_w = to_wide(&root);

        let mut vol_buf = [0u16; 128];
        let mut label_name = String::new();
        unsafe {
            if GetVolumeInformationW(
                PCWSTR(root_w.as_ptr()),
                Some(&mut vol_buf),
                None,
                None,
                None,
                None,
            )
            .is_ok()
            {
                let nul = vol_buf.iter().position(|&c| c == 0).unwrap_or(vol_buf.len());
                label_name = String::from_utf16_lossy(&vol_buf[..nul]);
            }
        }

        let mut free_bytes = 0u64;
        let mut total_bytes = 0u64;
        unsafe {
            let _ = GetDiskFreeSpaceExW(
                PCWSTR(root_w.as_ptr()),
                Some(&mut free_bytes),
                Some(&mut total_bytes),
                None,
            );
        }

        let label = if label_name.trim().is_empty() {
            format!("Local Disk ({letter}:)")
        } else {
            format!("{label_name} ({letter}:)")
        };

        out.push(DriveInfo {
            root,
            label,
            free_bytes,
            total_bytes,
        });
    }
    out
}

/// Enumerates installed WSL distributions from `HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss`.
pub fn enumerate_wsl_distros() -> Vec<String> {
    unsafe {
        let subkey_w = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Lxss");
        let mut root_key: HKEY = zeroed();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_ENUMERATE_SUB_KEYS | KEY_QUERY_VALUE,
            &mut root_key,
        )
        .is_err()
        {
            return Vec::new();
        }

        let read_reg_sz = |hkey: HKEY, name: &str| -> Option<String> {
            let val_w = to_wide(name);
            let mut reg_type = REG_VALUE_TYPE(0);
            let mut buf = [0u16; 260];
            let mut bytes = (buf.len() * size_of::<u16>()) as u32;
            if RegQueryValueExW(
                hkey,
                PCWSTR(val_w.as_ptr()),
                None,
                Some(&mut reg_type),
                Some(buf.as_mut_ptr() as *mut u8),
                Some(&mut bytes),
            )
            .is_ok()
                && reg_type == REG_SZ
            {
                let u16_len = (bytes as usize / 2).min(buf.len());
                let end = buf[..u16_len]
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(u16_len);
                let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
            None
        };

        let default_guid = read_reg_sz(root_key, "DefaultDistribution");
        let mut entries: Vec<(bool, String)> = Vec::new();
        let mut idx = 0u32;
        loop {
            let mut name_buf = [0u16; 260];
            let mut name_len = name_buf.len() as u32;
            let res = RegEnumKeyExW(
                root_key,
                idx,
                PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                PWSTR::null(),
                None,
                None,
            );
            idx += 1;
            if res.is_err() {
                if res == ERROR_NO_MORE_ITEMS.into() {
                    break;
                }
                break;
            }
            let sub_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            let sub_w = to_wide(&sub_name);
            let mut child_key: HKEY = zeroed();
            if RegOpenKeyExW(
                root_key,
                PCWSTR(sub_w.as_ptr()),
                0,
                KEY_QUERY_VALUE,
                &mut child_key,
            )
            .is_ok()
            {
                if let Some(distro) = read_reg_sz(child_key, "DistributionName") {
                    let is_default = default_guid
                        .as_deref()
                        .is_some_and(|g| g.eq_ignore_ascii_case(&sub_name));
                    entries.push((is_default, distro));
                }
                let _ = RegCloseKey(child_key);
            }
        }
        let _ = RegCloseKey(root_key);

        entries.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.to_ascii_lowercase().cmp(&b.1.to_ascii_lowercase()))
        });
        let mut out = Vec::with_capacity(entries.len());
        for (_, d) in entries {
            if !out.iter().any(|existing: &String| existing.eq_ignore_ascii_case(&d)) {
                out.push(d);
            }
        }
        out
    }
}

/// Reads directory entries using Win32 metadata (fast, low memory, supports WSL & `\\?\` long paths).
pub fn read_dir_entries(path: &str, show_hidden: bool) -> Result<Vec<FileEntry>, String> {
    if is_wsl_root(path) {
        let distros = enumerate_wsl_distros();
        if distros.is_empty() {
            return Err("No WSL distributions found".to_string());
        }
        let prefix = wsl_root_prefix(path);
        return Ok(distros
            .into_iter()
            .map(|name| FileEntry {
                name_lower: name.to_lowercase(),
                path: format!("{prefix}\\{name}"),
                name,
                is_dir: true,
                size: 0,
                modified_secs: 0,
                modified_str: String::new(),
                type_label: "WSL Distribution".to_string(),
                extension: String::new(),
                is_hidden: false,
            })
            .collect());
    }

    let tz_offset = local_utc_offset_secs();
    let open_path = maybe_extended_path(path);
    let rd = fs::read_dir(&open_path).map_err(|e| format!("Cannot open {path}: {e}"))?;
    let mut out = Vec::new();

    for item in rd.flatten() {
        let name = item.file_name().to_string_lossy().to_string();
        let full_path = strip_extended_length_prefix(&item.path().to_string_lossy());
        let ext_child = maybe_extended_path(&full_path);
        let Ok(meta) = item.metadata().or_else(|_| fs::symlink_metadata(&ext_child)) else {
            continue;
        };

        let attrs = meta.file_attributes();
        let is_hidden = (attrs & FILE_ATTRIBUTE_HIDDEN.0) != 0 || name.starts_with('.');
        if !show_hidden && is_hidden {
            continue;
        }

        let is_dir = meta.is_dir()
            || (meta.file_type().is_symlink() && fs::metadata(&ext_child).is_ok_and(|m| m.is_dir()));
        let size = if is_dir { 0 } else { meta.len() };
        let modified_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let modified_str = if modified_secs > 0 {
            format_unix_timestamp(modified_secs + tz_offset)
        } else {
            String::new()
        };

        let extension = if is_dir {
            String::new()
        } else {
            Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default()
        };
        let type_label = friendly_type_label(is_dir, &extension);

        out.push(FileEntry {
            name_lower: name.to_lowercase(),
            name,
            path: full_path,
            is_dir,
            size,
            modified_secs,
            modified_str,
            type_label,
            extension,
            is_hidden,
        });
    }

    Ok(out)
}

enum IconJob {
    DirFolder,
    Computer,
    Entry {
        path: String,
        ext: String,
        is_dir: bool,
    },
    Thumbnail {
        path: String,
        ext: String,
        is_dir: bool,
    },
    Drive(String),
    SidebarPath(String),
}

struct IconRequest {
    key: String,
    size: i32,
    job: IconJob,
}

struct IconMap {
    icons: BoundedLruCache<String, Option<Arc<IconPixels>>>,
    pending: HashSet<String>,
}

/// Non-blocking icon & thumbnail cache backed by a dedicated COM STA worker thread extracting
/// premultiplied BGRA bitmaps so Direct2D `WM_PAINT` never blocks on shell icon I/O.
pub struct AsyncIconStore {
    map: Arc<Mutex<IconMap>>,
    tx: Sender<IconRequest>,
}

impl AsyncIconStore {
    pub fn new(notify_hwnd: HWND, notify_msg: u32) -> Self {
        let map = Arc::new(Mutex::new(IconMap {
            icons: BoundedLruCache::new(320),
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
                while batch.len() < 24 {
                    match rx.try_recv() {
                        Ok(more) => batch.push(more),
                        Err(_) => break,
                    }
                }

                for item in batch {
                    let pixels = match &item.job {
                        IconJob::DirFolder => extract_shfi_pixels(
                            "folder",
                            FILE_ATTRIBUTE_DIRECTORY.0,
                            true,
                            item.size >= 28,
                        ),
                        IconJob::Computer => extract_shfi_pixels(
                            "C:\\Windows\\System32\\imageres.dll",
                            FILE_ATTRIBUTE_NORMAL.0,
                            false,
                            item.size >= 28,
                        ),
                        IconJob::Entry { path, ext, is_dir } => {
                            if *is_dir {
                                extract_shfi_pixels(
                                    "folder",
                                    FILE_ATTRIBUTE_DIRECTORY.0,
                                    true,
                                    item.size >= 28,
                                )
                            } else if !path.is_empty()
                                && matches!(ext.as_str(), "exe" | "lnk" | "ico" | "url")
                            {
                                extract_via_shell_item(path, item.size).or_else(|| {
                                    extract_shfi_pixels(
                                        path,
                                        FILE_ATTRIBUTE_NORMAL.0,
                                        false,
                                        item.size >= 28,
                                    )
                                })
                            } else {
                                let dummy = if ext.is_empty() {
                                    "file".to_string()
                                } else {
                                    format!("file.{ext}")
                                };
                                extract_shfi_pixels(
                                    &dummy,
                                    FILE_ATTRIBUTE_NORMAL.0,
                                    true,
                                    item.size >= 28,
                                )
                            }
                        }
                        IconJob::Thumbnail { path, ext, is_dir } => {
                            if *is_dir {
                                extract_shell_item_image(
                                    path,
                                    item.size,
                                    SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK,
                                )
                                .or_else(|| {
                                    extract_shfi_pixels(
                                        "folder",
                                        FILE_ATTRIBUTE_DIRECTORY.0,
                                        true,
                                        true,
                                    )
                                })
                            } else {
                                extract_shell_item_image(
                                    path,
                                    item.size,
                                    SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK,
                                )
                                .or_else(|| {
                                    let dummy = if ext.is_empty() {
                                        "file".to_string()
                                    } else {
                                        format!("file.{ext}")
                                    };
                                    extract_shfi_pixels(&dummy, FILE_ATTRIBUTE_NORMAL.0, true, true)
                                })
                            }
                        }
                        IconJob::Drive(root) => extract_shfi_pixels(
                            root,
                            FILE_ATTRIBUTE_DIRECTORY.0,
                            false,
                            item.size >= 28,
                        ),
                        IconJob::SidebarPath(path) => extract_via_shell_item(path, item.size)
                            .or_else(|| {
                                extract_shfi_pixels(
                                    path,
                                    FILE_ATTRIBUTE_DIRECTORY.0,
                                    false,
                                    item.size >= 28,
                                )
                            })
                            .or_else(|| {
                                extract_shfi_pixels(
                                    "folder",
                                    FILE_ATTRIBUTE_DIRECTORY.0,
                                    true,
                                    item.size >= 28,
                                )
                            }),
                    }
                    .map(Arc::new);

                    let mut g = worker_map.lock();
                    g.pending.remove(&item.key);
                    g.icons.insert(item.key, pixels);
                }

                if !worker_repaint.swap(true, Ordering::SeqCst) {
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

    fn get_or_send(&self, key: String, size: i32, job: IconJob) -> Option<(String, Arc<IconPixels>)> {
        let mut g = self.map.lock();
        if let Some(cached) = g.icons.get(&key) {
            return cached.as_ref().map(|px| (key, Arc::clone(px)));
        }
        if g.pending.insert(key.clone()) {
            let _ = self.tx.send(IconRequest { key, size, job });
        }
        None
    }

    pub fn get_or_queue_entry(&self, entry: &FileEntry, size: i32) -> Option<(String, Arc<IconPixels>)> {
        let is_unc = entry.path.starts_with("\\\\");
        let key = if entry.is_dir {
            format!("__DIR__@{size}")
        } else if !is_unc && matches!(entry.extension.as_str(), "exe" | "lnk" | "ico" | "url") {
            format!("path:{}@{size}", entry.path.to_ascii_lowercase())
        } else {
            format!("ext:{}@{size}", entry.extension)
        };
        let job = if entry.is_dir {
            IconJob::DirFolder
        } else {
            IconJob::Entry {
                path: if is_unc { String::new() } else { entry.path.clone() },
                ext: entry.extension.clone(),
                is_dir: false,
            }
        };
        self.get_or_send(key, size, job)
    }

    pub fn get_or_queue_thumbnail(
        &self,
        entry: &FileEntry,
        size: i32,
    ) -> Option<(String, Arc<IconPixels>)> {
        if entry.path.starts_with("\\\\") {
            return self.get_or_queue_entry(entry, size.min(48));
        }
        let key = format!("thumb:{}@{size}", entry.path.to_ascii_lowercase());
        let job = IconJob::Thumbnail {
            path: entry.path.clone(),
            ext: entry.extension.clone(),
            is_dir: entry.is_dir,
        };
        self.get_or_send(key, size, job)
    }

    pub fn get_or_queue_drive(&self, root: &str, size: i32) -> Option<(String, Arc<IconPixels>)> {
        let key = format!("drv:{}@{size}", root.to_ascii_lowercase());
        self.get_or_send(key, size, IconJob::Drive(root.to_string()))
    }

    pub fn get_or_queue_folder(&self, size: i32) -> Option<(String, Arc<IconPixels>)> {
        self.get_or_send(format!("__DIR__@{size}"), size, IconJob::DirFolder)
    }

    pub fn get_or_queue_path(&self, path: &str, size: i32) -> Option<(String, Arc<IconPixels>)> {
        if path == "__THIS_PC__" {
            return self.get_or_send(format!("__THIS_PC__@{size}"), size, IconJob::Computer);
        }
        if path.starts_with("\\\\") {
            return self.get_or_queue_folder(size);
        }
        let key = format!("spath:{}@{size}", path.to_ascii_lowercase());
        self.get_or_send(key, size, IconJob::SidebarPath(path.to_string()))
    }

    pub fn evict_thumbnails(&self) {
        let mut g = self.map.lock();
        g.icons.retain(|k, _| !k.starts_with("thumb:"));
        g.pending.retain(|k| !k.starts_with("thumb:"));
    }

    pub fn clear(&self) {
        let mut g = self.map.lock();
        g.icons.clear();
        g.pending.clear();
    }
}

fn extract_via_shell_item(path: &str, size: i32) -> Option<IconPixels> {
    extract_shell_item_image(path, size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
}

fn extract_shfi_pixels(target: &str, attr: u32, use_attrs: bool, large: bool) -> Option<IconPixels> {
    let mut shfi = SHFILEINFOW::default();
    let mut flags = SHGFI_ICON | if large { SHGFI_LARGEICON } else { SHGFI_SMALLICON };
    if use_attrs {
        flags |= SHGFI_USEFILEATTRIBUTES;
    }
    let wide = to_wide(target);
    let res = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(attr),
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
        return px;
    }
    if !use_attrs {
        return extract_shfi_pixels("file", FILE_ATTRIBUTE_NORMAL.0, true, large);
    }
    None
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

/// Copies UTF-16 text to the clipboard.
pub fn copy_text_to_clipboard(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    let byte_len = wide.len() * size_of::<u16>();
    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) {
            let ptr = GlobalLock(hmem) as *mut u16;
            if !ptr.is_null() {
                copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(hmem);
                let _ = SetClipboardData(CF_UNICODETEXT_ID, HANDLE(hmem.0));
            }
        }
        let _ = CloseClipboard();
    }
}

/// Writes `CF_HDROP` + `Preferred DropEffect` to the Windows clipboard for Cut/Copy compatibility.
pub fn clipboard_set_files(hwnd: HWND, paths: &[String], is_cut: bool) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut wide_list: Vec<u16> = Vec::new();
    for p in paths {
        wide_list.extend(p.encode_utf16());
        wide_list.push(0);
    }
    wide_list.push(0); // double null terminator

    let header_bytes = size_of::<DROPFILES>();
    let total_bytes = header_bytes + wide_list.len() * size_of::<u16>();

    unsafe {
        OpenClipboard(hwnd).map_err(|e| format!("OpenClipboard failed: {e}"))?;
        let _ = EmptyClipboard();

        let hdrop_mem = GlobalAlloc(GMEM_MOVEABLE, total_bytes)
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let ptr = GlobalLock(hdrop_mem) as *mut u8;
        if !ptr.is_null() {
            let df = DROPFILES {
                pFiles: header_bytes as u32,
                pt: POINT { x: 0, y: 0 },
                fNC: BOOL(0),
                fWide: BOOL(1),
            };
            std::ptr::write(ptr as *mut DROPFILES, df);
            let dst = ptr.add(header_bytes) as *mut u16;
            copy_nonoverlapping(wide_list.as_ptr(), dst, wide_list.len());
            let _ = GlobalUnlock(hdrop_mem);
            let _ = SetClipboardData(CF_HDROP.0 as u32, HANDLE(hdrop_mem.0));
        }

        let pref_name = to_wide("Preferred DropEffect");
        let fmt_pref = RegisterClipboardFormatW(PCWSTR(pref_name.as_ptr()));
        if fmt_pref != 0 {
            if let Ok(hpref) = GlobalAlloc(GMEM_MOVEABLE, size_of::<u32>()) {
                let p_eff = GlobalLock(hpref) as *mut u32;
                if !p_eff.is_null() {
                    *p_eff = if is_cut {
                        DROPEFFECT_MOVE.0
                    } else {
                        DROPEFFECT_COPY.0
                    };
                    let _ = GlobalUnlock(hpref);
                    let _ = SetClipboardData(fmt_pref, HANDLE(hpref.0));
                }
            }
        }

        let _ = CloseClipboard();
    }
    Ok(())
}

/// Reads `CF_HDROP` + `Preferred DropEffect` from the Windows clipboard.
pub fn clipboard_get_files(hwnd: HWND) -> Option<(Vec<String>, bool)> {
    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return None;
        }

        let mut files = Vec::new();
        if let Ok(handle) = GetClipboardData(CF_HDROP.0 as u32) {
            if !handle.is_invalid() {
                let hdrop = HDROP(handle.0);
                let count = DragQueryFileW(hdrop, u32::MAX, None);
                for idx in 0..count {
                    let needed = DragQueryFileW(hdrop, idx, None);
                    if needed > 0 {
                        let mut buf = vec![0u16; (needed + 1) as usize];
                        let written = DragQueryFileW(hdrop, idx, Some(&mut buf));
                        if written > 0 {
                            files.push(String::from_utf16_lossy(&buf[..written as usize]));
                        }
                    }
                }
            }
        }

        let mut is_move = false;
        let pref_name = to_wide("Preferred DropEffect");
        let fmt_pref = RegisterClipboardFormatW(PCWSTR(pref_name.as_ptr()));
        if fmt_pref != 0 {
            if let Ok(handle) = GetClipboardData(fmt_pref) {
                if !handle.is_invalid() {
                    let hglobal = HGLOBAL(handle.0);
                    let ptr = GlobalLock(hglobal) as *const u32;
                    if !ptr.is_null() {
                        is_move = (*ptr & DROPEFFECT_MOVE.0) != 0;
                        let _ = GlobalUnlock(hglobal);
                    }
                }
            }
        }

        let _ = CloseClipboard();
        if files.is_empty() {
            None
        } else {
            Some((files, is_move))
        }
    }
}

/// Deletes files to the Windows Recycle Bin (or permanently if `permanent` is true) via COM `IFileOperation`.
pub fn delete_paths(hwnd: HWND, paths: &[String], permanent: bool) -> Result<(), String> {
    com_delete_paths(hwnd, paths, permanent)
}

/// Copies or moves files/directories into `dest_dir` via COM `IFileOperation`, avoiding overwrite collisions
/// and returning `(count, Option<UndoRecord>)`.
pub fn paste_files(
    hwnd: HWND,
    dest_dir: &str,
    sources: &[String],
    is_move: bool,
) -> Result<(usize, Option<UndoRecord>), String> {
    let dest_ext = PathBuf::from(maybe_extended_path(dest_dir));
    if !dest_ext.is_dir() {
        return Err("Destination is not a directory".to_string());
    }
    let dest_clean = strip_extended_length_prefix(dest_dir);
    let dest_base = Path::new(&dest_clean);

    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut reserved: HashSet<String> = HashSet::new();
    for src_str in sources {
        let src_clean = strip_extended_length_prefix(src_str);
        if !Path::new(&maybe_extended_path(&src_clean)).exists() {
            continue;
        }
        let Some(file_name) = Path::new(&src_clean).file_name() else {
            continue;
        };
        let target = unique_dest_path(dest_base, file_name, &mut reserved);
        pairs.push((src_clean, target.to_string_lossy().to_string()));
    }

    let completed = com_copy_or_move_pairs(hwnd, &pairs, is_move)?;
    let count = completed.len();
    let undo = if count == 0 {
        None
    } else if is_move {
        Some(UndoRecord::moved(completed))
    } else {
        Some(UndoRecord::copy(
            completed.into_iter().map(|(_, dst)| dst).collect(),
        ))
    };
    Ok((count, undo))
}

fn unique_dest_path(dir: &Path, name: &OsStr, reserved: &mut HashSet<String>) -> PathBuf {
    let mut try_claim = |candidate: PathBuf| -> Option<PathBuf> {
        let s = candidate.to_string_lossy().to_string();
        let key = s.to_ascii_lowercase();
        if !reserved.contains(&key) && !Path::new(&maybe_extended_path(&s)).exists() {
            reserved.insert(key);
            Some(candidate)
        } else {
            None
        }
    };

    if let Some(ok) = try_claim(dir.join(name)) {
        return ok;
    }
    let name_str = name.to_string_lossy();
    let p = Path::new(name_str.as_ref());
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(name_str.as_ref());
    let ext = p.extension().and_then(|e| e.to_str());
    for i in 1..=999 {
        let suffix = if i == 1 {
            " - Copy".to_string()
        } else {
            format!(" - Copy ({i})")
        };
        let next_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem}{suffix}.{e}"),
            _ => format!("{stem}{suffix}"),
        };
        if let Some(ok) = try_claim(dir.join(next_name)) {
            return ok;
        }
    }
    let fallback = dir.join(format!("{name_str}_copy"));
    reserved.insert(fallback.to_string_lossy().to_ascii_lowercase());
    fallback
}

pub fn create_new_folder(hwnd: HWND, dir: &str) -> Result<String, String> {
    com_new_folder(hwnd, dir)
}

pub fn rename_entry(hwnd: HWND, old_path: &str, new_name: &str) -> Result<String, String> {
    com_rename_item(hwnd, old_path, new_name)
}

pub fn shell_open_async(file: String, params: Option<String>) {
    std::thread::spawn(move || {
        shell_open(HWND::default(), &file, params.as_deref());
    });
}

pub fn shell_open(hwnd: HWND, file: &str, params: Option<&str>) {
    let verb_w = to_wide("open");
    let file_w = to_wide(file);
    let params_w = params.map(to_wide);
    let params_ptr = params_w
        .as_ref()
        .map(|v| PCWSTR(v.as_ptr()))
        .unwrap_or(PCWSTR::null());

    unsafe {
        ShellExecuteW(
            hwnd,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(file_w.as_ptr()),
            params_ptr,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn open_properties_async(hwnd: HWND, path: String) {
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        open_properties(HWND(hwnd_raw as *mut _), &path);
    });
}

pub fn open_properties(hwnd: HWND, path: &str) {
    let verb_w = to_wide("properties");
    let file_w = to_wide(path);
    let mut sei: SHELLEXECUTEINFOW = unsafe { zeroed() };
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_INVOKEIDLIST;
    sei.hwnd = hwnd;
    sei.lpVerb = PCWSTR(verb_w.as_ptr());
    sei.lpFile = PCWSTR(file_w.as_ptr());
    sei.nShow = SW_SHOWNORMAL.0;
    unsafe {
        let _ = ShellExecuteExW(&mut sei);
    }
}

pub fn open_terminal_async(dir: String) {
    std::thread::spawn(move || {
        open_terminal(HWND::default(), &dir);
    });
}

pub fn open_terminal(hwnd: HWND, dir: &str) {
    let wt_path = std::env::var("LOCALAPPDATA")
        .map(|l| PathBuf::from(l).join("Microsoft\\WindowsApps\\wt.exe"))
        .ok();
    if wt_path.as_ref().map(|p| p.exists()).unwrap_or(false) {
        let args = format!("-d \"{dir}\"");
        shell_open(hwnd, "wt.exe", Some(&args));
    } else {
        let args = format!("-NoExit -Command Set-Location -LiteralPath '{dir}'");
        shell_open(hwnd, "powershell.exe", Some(&args));
    }
}

pub fn open_quicksearch_scoped_async(sender_hwnd: HWND, dir: Option<String>) {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let sender_raw = sender_hwnd.0 as isize;
    std::thread::spawn(move || {
        open_quicksearch_scoped(HWND(sender_raw as *mut _), dir.as_deref());
    });
}

pub fn open_quicksearch_scoped(hwnd: HWND, dir: Option<&str>) {
    const QS_WINDOW_CLASS: &str = "QuickSearchPopupClass";
    const COPYDATA_SHOW_DIR: usize = 0x5153_0001;
    const COPYDATA_SHOW_SPOTLIGHT: usize = 0x5153_0002;

    let class_w = to_wide(QS_WINDOW_CLASS);
    if let Ok(existing) = unsafe { FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) } {
        if !existing.0.is_null() {
            let sent_ok = if let Some(d) = dir.filter(|s| !s.trim().is_empty()) {
                let bytes = d.as_bytes();
                let cds = COPYDATASTRUCT {
                    dwData: COPYDATA_SHOW_DIR,
                    cbData: bytes.len() as u32,
                    lpData: bytes.as_ptr() as *mut c_void,
                };
                unsafe {
                    SendMessageW(
                        existing,
                        WM_COPYDATA,
                        WPARAM(hwnd.0 as usize),
                        LPARAM(&cds as *const _ as isize),
                    )
                    .0 != 0
                }
            } else {
                let cds = COPYDATASTRUCT {
                    dwData: COPYDATA_SHOW_SPOTLIGHT,
                    cbData: 0,
                    lpData: std::ptr::null_mut(),
                };
                unsafe {
                    SendMessageW(
                        existing,
                        WM_COPYDATA,
                        WPARAM(hwnd.0 as usize),
                        LPARAM(&cds as *const _ as isize),
                    )
                    .0 != 0
                }
            };
            if sent_ok {
                return;
            }
        }
    }

    let sibling = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("quicksearch.exe")))
        .filter(|p| p.is_file());
    let qs_path = sibling.unwrap_or_else(|| {
        std::env::var("LOCALAPPDATA")
            .map(|d| PathBuf::from(d).join("WinLite").join("bin").join("quicksearch.exe"))
            .unwrap_or_else(|_| PathBuf::from("quicksearch.exe"))
    });
    if qs_path.is_file() {
        let args = match dir.filter(|s| !s.trim().is_empty()) {
            Some(d) => format!("--dir \"{d}\""),
            None => "--spotlight".to_string(),
        };
        let qs_str = qs_path.to_string_lossy().to_string();
        shell_open(hwnd, &qs_str, Some(&args));
    }
}

/// Resolves user Quick Access directories (`Desktop`, `Downloads`, `Documents`, `Pictures`, `Videos`, `Music`).
pub fn quick_access_dirs() -> Vec<(String, String)> {
    let mut items = Vec::new();
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let base = PathBuf::from(profile);
        for name in ["Desktop", "Downloads", "Documents", "Pictures", "Videos", "Music"] {
            let p = base.join(name);
            if p.is_dir() {
                items.push((name.to_string(), p.to_string_lossy().to_string()));
            }
        }
    }
    items
}

/// Initializes OLE on the UI thread for `RegisterDragDrop` and `DoDragDrop`.
pub fn init_ole() -> bool {
    unsafe {
        if OleInitialize(None).is_ok() {
            return true;
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        false
    }
}

pub fn uninit_ole() {
    unsafe {
        OleUninitialize();
    }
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

#[implement(IDropTarget)]
struct ExplorerDropTarget {
    hwnd: HWND,
    allow_drop: RefCell<bool>,
}

fn hdrop_format_etc() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn compute_drag_effect(grfkeystate: MODIFIERKEYS_FLAGS, allow: bool) -> DROPEFFECT {
    if !allow {
        return DROPEFFECT_NONE;
    }
    if (grfkeystate.0 & MK_CONTROL.0) != 0 && (grfkeystate.0 & MK_SHIFT.0) == 0 {
        DROPEFFECT_COPY
    } else {
        DROPEFFECT_MOVE
    }
}

impl IDropTarget_Impl for ExplorerDropTarget_Impl {
    fn DragEnter(
        &self,
        pdataobj: Option<&IDataObject>,
        grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let has_hdrop = if let Some(obj) = pdataobj {
            let fmt = hdrop_format_etc();
            unsafe { obj.QueryGetData(&fmt) == S_OK }
        } else {
            false
        };
        *self.allow_drop.borrow_mut() = has_hdrop;
        unsafe {
            if !pdweffect.is_null() {
                *pdweffect = compute_drag_effect(grfkeystate, has_hdrop);
            }
            if has_hdrop {
                let _ = PostMessageW(
                    self.hwnd,
                    WM_EXPLORER_DRAG_OVER,
                    WPARAM(pt.x as isize as usize),
                    LPARAM(pt.y as isize),
                );
            }
        }
        Ok(())
    }

    fn DragOver(
        &self,
        grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let allow = *self.allow_drop.borrow();
        unsafe {
            if !pdweffect.is_null() {
                *pdweffect = compute_drag_effect(grfkeystate, allow);
            }
            if allow {
                let _ = PostMessageW(
                    self.hwnd,
                    WM_EXPLORER_DRAG_OVER,
                    WPARAM(pt.x as isize as usize),
                    LPARAM(pt.y as isize),
                );
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        *self.allow_drop.borrow_mut() = false;
        unsafe {
            let _ = PostMessageW(self.hwnd, WM_EXPLORER_DRAG_LEAVE, WPARAM(0), LPARAM(0));
        }
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: Option<&IDataObject>,
        grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let allow = *self.allow_drop.borrow();
        *self.allow_drop.borrow_mut() = false;
        if !allow {
            unsafe {
                if !pdweffect.is_null() {
                    *pdweffect = DROPEFFECT_NONE;
                }
                let _ = PostMessageW(self.hwnd, WM_EXPLORER_DRAG_LEAVE, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }

        let Some(obj) = pdataobj else {
            return Ok(());
        };
        let fmt = hdrop_format_etc();
        let mut files = Vec::new();
        unsafe {
            if let Ok(mut medium) = obj.GetData(&fmt) {
                let hdrop = HDROP(medium.u.hGlobal.0);
                let count = DragQueryFileW(hdrop, u32::MAX, None);
                for i in 0..count {
                    let len = DragQueryFileW(hdrop, i, None);
                    if len > 0 {
                        let mut buf = vec![0u16; (len + 1) as usize];
                        let got = DragQueryFileW(hdrop, i, Some(&mut buf));
                        if got > 0 {
                            files.push(String::from_utf16_lossy(&buf[..got as usize]));
                        }
                    }
                }
                ReleaseStgMedium(&mut medium);
            }
        }

        let ctrl_held = (grfkeystate.0 & MK_CONTROL.0) != 0;
        let shift_held = (grfkeystate.0 & MK_SHIFT.0) != 0;
        unsafe {
            if !pdweffect.is_null() {
                *pdweffect = compute_drag_effect(grfkeystate, !files.is_empty());
            }
            if !files.is_empty() {
                let payload = Box::new(DropPayload {
                    files,
                    screen_x: pt.x,
                    screen_y: pt.y,
                    ctrl_held,
                    shift_held,
                });
                let ptr = Box::into_raw(payload);
                if PostMessageW(self.hwnd, WM_EXPLORER_DROP, WPARAM(0), LPARAM(ptr as isize)).is_err()
                {
                    drop(Box::from_raw(ptr));
                }
            } else {
                let _ = PostMessageW(self.hwnd, WM_EXPLORER_DRAG_LEAVE, WPARAM(0), LPARAM(0));
            }
        }
        Ok(())
    }
}

pub fn register_drop_target(hwnd: HWND) -> bool {
    let target: IDropTarget = ExplorerDropTarget {
        hwnd,
        allow_drop: RefCell::new(false),
    }
    .into();
    unsafe { RegisterDragDrop(hwnd, &target).is_ok() }
}

pub fn unregister_drop_target(hwnd: HWND) {
    unsafe {
        let _ = RevokeDragDrop(hwnd);
    }
}

#[implement(IDropSource)]
struct ExplorerDropSource;

impl IDropSource_Impl for ExplorerDropSource_Impl {
    fn QueryContinueDrag(
        &self,
        fescapepressed: BOOL,
        grfkeystate: MODIFIERKEYS_FLAGS,
    ) -> windows::core::HRESULT {
        if fescapepressed.as_bool() {
            return DRAGDROP_S_CANCEL;
        }
        if (grfkeystate.0 & MK_LBUTTON.0) == 0 {
            return DRAGDROP_S_DROP;
        }
        S_OK
    }

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> windows::core::HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Initiates a synchronous OLE drag-and-drop operation for the given files/folders.
/// Must be called on the UI thread WITHOUT holding `STATE.lock()`.
pub fn start_drag_drop(paths: &[String]) -> DROPEFFECT {
    if paths.is_empty() {
        return DROPEFFECT_NONE;
    }
    unsafe {
        let first_w = to_wide(&paths[0]);
        let mut first_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        if SHParseDisplayName(PCWSTR(first_w.as_ptr()), None, &mut first_pidl, 0, None).is_err()
            || first_pidl.is_null()
        {
            return DROPEFFECT_NONE;
        }

        let mut owned = OwnedPidlList(vec![first_pidl]);
        let mut first_child: *mut ITEMIDLIST = std::ptr::null_mut();
        let mut parent_copy_ptr: *mut ITEMIDLIST = std::ptr::null_mut();
        let mut child_ptrs: Vec<*const ITEMIDLIST> = Vec::new();

        if SHBindToParent::<IShellFolder>(first_pidl, Some(&mut first_child)).is_ok()
            && !first_child.is_null()
        {
            if let Some(parent_p) = Path::new(&paths[0]).parent() {
                let p_str = parent_p.to_string_lossy();
                let pw = to_wide(&p_str);
                let _ = SHParseDisplayName(PCWSTR(pw.as_ptr()), None, &mut parent_copy_ptr, 0, None);
                if !parent_copy_ptr.is_null() {
                    owned.0.push(parent_copy_ptr);
                }
            }
            child_ptrs.push(first_child as *const ITEMIDLIST);
            for extra in paths.iter().skip(1) {
                let ew = to_wide(extra);
                let mut ep: *mut ITEMIDLIST = std::ptr::null_mut();
                if SHParseDisplayName(PCWSTR(ew.as_ptr()), None, &mut ep, 0, None).is_ok()
                    && !ep.is_null()
                {
                    owned.0.push(ep);
                    let mut ec: *mut ITEMIDLIST = std::ptr::null_mut();
                    if SHBindToParent::<IShellFolder>(ep, Some(&mut ec)).is_ok() && !ec.is_null() {
                        child_ptrs.push(ec as *const ITEMIDLIST);
                    }
                }
            }
        }

        let data_obj: IDataObject = match if !parent_copy_ptr.is_null() && !child_ptrs.is_empty() {
            SHCreateDataObject(Some(parent_copy_ptr as *const _), Some(&child_ptrs), None)
        } else {
            let full_ptrs: Vec<*const ITEMIDLIST> = vec![first_pidl as *const ITEMIDLIST];
            SHCreateDataObject(None, Some(&full_ptrs), None)
        } {
            Ok(obj) => obj,
            Err(_) => return DROPEFFECT_NONE,
        };

        let drop_src: IDropSource = ExplorerDropSource.into();
        let mut effect = DROPEFFECT_NONE;
        let hr = DoDragDrop(
            &data_obj,
            &drop_src,
            DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
            &mut effect,
        );
        if hr == DRAGDROP_S_DROP || hr == S_FALSE || hr == S_OK {
            effect
        } else {
            DROPEFFECT_NONE
        }
    }
}

/// Drops files into `dest_dir` via COM `IFileOperation`, using Windows Explorer semantics:
/// Ctrl forces Copy, Shift forces Move, default Moves on same drive and Copies across drives.
/// Skips self/descendant drops and same-parent moves. Returns `(moved_count, copied_count, undo_records)`.
pub fn drop_files(
    hwnd: HWND,
    dest_dir: &str,
    sources: &[String],
    ctrl_held: bool,
    shift_held: bool,
) -> Result<(usize, usize, Vec<UndoRecord>), String> {
    let dest_ext = PathBuf::from(maybe_extended_path(dest_dir));
    if !dest_ext.is_dir() {
        return Err("Destination is not a directory".to_string());
    }
    let dest_clean = strip_extended_length_prefix(dest_dir);
    let dest_base = Path::new(&dest_clean);

    let mut move_pairs: Vec<(String, String)> = Vec::new();
    let mut copy_pairs: Vec<(String, String)> = Vec::new();
    let mut reserved: HashSet<String> = HashSet::new();

    for src_str in sources {
        let src_clean = strip_extended_length_prefix(src_str);
        if !Path::new(&maybe_extended_path(&src_clean)).exists() {
            continue;
        }
        if is_self_or_descendant(&src_clean, &dest_clean) {
            continue;
        }

        let is_move = if ctrl_held && !shift_held {
            false
        } else if shift_held && !ctrl_held {
            true
        } else {
            same_drive(&src_clean, &dest_clean)
        };

        if is_move && is_same_parent(&src_clean, &dest_clean) {
            continue;
        }

        let Some(file_name) = Path::new(&src_clean).file_name() else {
            continue;
        };
        let target = unique_dest_path(dest_base, file_name, &mut reserved);
        let dst_str = target.to_string_lossy().to_string();
        if is_move {
            move_pairs.push((src_clean, dst_str));
        } else {
            copy_pairs.push((src_clean, dst_str));
        }
    }

    let moved_done = com_copy_or_move_pairs(hwnd, &move_pairs, true)?;
    let copied_done = com_copy_or_move_pairs(hwnd, &copy_pairs, false)?;
    let moved = moved_done.len();
    let copied = copied_done.len();

    let mut undos = Vec::new();
    if !moved_done.is_empty() {
        undos.push(UndoRecord::moved(moved_done));
    }
    if !copied_done.is_empty() {
        undos.push(UndoRecord::copy(
            copied_done.into_iter().map(|(_, dst)| dst).collect(),
        ));
    }
    Ok((moved, copied, undos))
}
