use std::collections::VecDeque;

pub const MAX_UNDO_ENTRIES: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoAction {
    Rename { old_path: String, new_path: String },
    NewFolder { path: String },
    Copy { created_paths: Vec<String> },
    Move { items: Vec<(String, String)> }, // (original_src, current_dest)
    RecycleDelete { original_paths: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoRecord {
    pub label: String,
    pub action: UndoAction,
}

impl UndoRecord {
    pub fn rename(old_path: String, new_path: String) -> Self {
        let old_name = file_name_part(&old_path);
        let new_name = file_name_part(&new_path);
        Self {
            label: format!("Rename {old_name} -> {new_name}"),
            action: UndoAction::Rename { old_path, new_path },
        }
    }

    pub fn new_folder(path: String) -> Self {
        let name = file_name_part(&path);
        Self {
            label: format!("New folder {name}"),
            action: UndoAction::NewFolder { path },
        }
    }

    pub fn copy(created_paths: Vec<String>) -> Self {
        let n = created_paths.len();
        Self {
            label: format!("Copy {n} item(s)"),
            action: UndoAction::Copy { created_paths },
        }
    }

    pub fn moved(items: Vec<(String, String)>) -> Self {
        let n = items.len();
        Self {
            label: format!("Move {n} item(s)"),
            action: UndoAction::Move { items },
        }
    }

    pub fn recycle_delete(original_paths: Vec<String>) -> Self {
        let n = original_paths.len();
        Self {
            label: format!("Delete {n} item(s)"),
            action: UndoAction::RecycleDelete { original_paths },
        }
    }

    pub fn is_empty_noop(&self) -> bool {
        match &self.action {
            UndoAction::Rename { old_path, new_path } => old_path == new_path,
            UndoAction::NewFolder { path } => path.is_empty(),
            UndoAction::Copy { created_paths } => created_paths.is_empty(),
            UndoAction::Move { items } => items.is_empty(),
            UndoAction::RecycleDelete { original_paths } => original_paths.is_empty(),
        }
    }
}

fn file_name_part(path: &str) -> &str {
    path.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
}

/// Bounded LIFO stack of reversible file operations for in-app `Ctrl+Z` undo.
#[derive(Debug, Clone)]
pub struct UndoStack {
    capacity: usize,
    entries: VecDeque<UndoRecord>,
}

impl Default for UndoStack {
    fn default() -> Self {
        Self::new(MAX_UNDO_ENTRIES)
    }
}

impl UndoStack {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: VecDeque::with_capacity(capacity.min(64)),
        }
    }

    pub fn push(&mut self, record: UndoRecord) {
        if record.is_empty_noop() {
            return;
        }
        if self.entries.len() >= self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(record);
    }

    pub fn pop(&mut self) -> Option<UndoRecord> {
        self.entries.pop_back()
    }

    pub fn peek_label(&self) -> Option<&str> {
        self.entries.back().map(|r| r.label.as_str())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(windows)]
pub mod win {
    use super::*;
    use crate::nav::{maybe_extended_path, strip_extended_length_prefix};
    use std::ffi::OsStr;
    use std::fs;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use windows::core::{GUID, PCSTR, PCWSTR, PWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, BHID_SFUIObject, FOLDERID_RecycleBinFolder, FileOperation, IContextMenu,
        IEnumShellItems, IFileOperation, IShellItem, IShellItem2, SHCreateItemFromParsingName,
        SHGetKnownFolderItem, CMF_NORMAL, CMINVOKECOMMANDINFO, FILEOPERATION_FLAGS,
        FOFX_ADDUNDORECORD, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOCONFIRMMKDIR, FOF_NOERRORUI,
        KF_FLAG_DEFAULT, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEEDITING,
    };
    use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, SW_SHOWNORMAL};

    const PKEY_RECYCLE_DELETED_FROM: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9b174b33_40ff_11d2_a27e_00c04fc30871),
        pid: 2,
    };

    struct ComScope(bool);

    impl ComScope {
        fn enter() -> Self {
            let ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
            Self(ok)
        }
    }

    impl Drop for ComScope {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    unsafe fn take_pwstr(pw: PWSTR) -> String {
        if pw.0.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while *pw.0.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(pw.0, len));
        CoTaskMemFree(Some(pw.0 as *const _));
        s
    }

    fn shell_item_from_path(path: &str) -> Result<IShellItem, String> {
        let clean = strip_extended_length_prefix(path);
        let wide = to_wide(&clean);
        unsafe {
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)
                .map_err(|e| format!("Cannot resolve shell item '{clean}': {e}"))
        }
    }

    fn create_file_op(hwnd: HWND, flags: FILEOPERATION_FLAGS) -> Result<IFileOperation, String> {
        unsafe {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)
                .map_err(|e| format!("CoCreateInstance(FileOperation) failed: {e}"))?;
            if !hwnd.0.is_null() {
                let _ = op.SetOwnerWindow(hwnd);
            }
            op.SetOperationFlags(flags)
                .map_err(|e| format!("SetOperationFlags failed: {e}"))?;
            Ok(op)
        }
    }

    const FOFX_RECYCLEONDELETE: FILEOPERATION_FLAGS = FILEOPERATION_FLAGS(0x0008_0000);
    const CMIC_MASK_FLAG_NO_UI: u32 = 0x0000_0400;

    fn copy_recursive_long(src: &Path, dst: &Path) -> Result<(), String> {
        let src_ext = PathBuf::from(maybe_extended_path(&src.to_string_lossy()));
        let dst_ext = PathBuf::from(maybe_extended_path(&dst.to_string_lossy()));
        let meta = fs::symlink_metadata(&src_ext)
            .map_err(|e| format!("Failed inspecting {}: {e}", src.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!("Skipping symlink during long-path copy: {}", src.display()));
        }
        if meta.is_dir() {
            fs::create_dir_all(&dst_ext)
                .map_err(|e| format!("Failed creating {}: {e}", dst.display()))?;
            let rd = fs::read_dir(&src_ext)
                .map_err(|e| format!("Failed reading {}: {e}", src.display()))?;
            for entry in rd.flatten() {
                copy_recursive_long(&entry.path(), &dst.join(entry.file_name()))?;
            }
            Ok(())
        } else {
            fs::copy(&src_ext, &dst_ext)
                .map(|_| ())
                .map_err(|e| format!("Failed copying {}: {e}", src.display()))
        }
    }

    /// Deletes files/folders via COM `IFileOperation` (Recycle Bin when `!permanent`).
    pub fn com_delete_paths(hwnd: HWND, paths: &[String], permanent: bool) -> Result<(), String> {
        if paths.is_empty() {
            return Ok(());
        }
        let _com = ComScope::enter();
        let flags = if permanent {
            FOF_NOCONFIRMATION | FOF_NOERRORUI
        } else {
            FOF_ALLOWUNDO
                | FOFX_ADDUNDORECORD
                | FOFX_RECYCLEONDELETE
                | FOF_NOCONFIRMATION
                | FOF_NOERRORUI
        };

        let mut long_fallback: Vec<String> = Vec::new();
        let op = create_file_op(hwnd, flags)?;
        let mut queued = 0usize;

        for p in paths {
            let clean = strip_extended_length_prefix(p);
            if !permanent && clean.starts_with("\\\\") {
                return Err(
                    "Recycle Bin is not supported for network/WSL paths; use Shift+Delete"
                        .to_string(),
                );
            }
            if clean.encode_utf16().count() >= 255 {
                if !permanent {
                    return Err(
                        "Cannot move >260-char path to Recycle Bin; use Shift+Delete".to_string(),
                    );
                }
                long_fallback.push(p.clone());
                continue;
            }
            match shell_item_from_path(&clean) {
                Ok(item) => unsafe {
                    op.DeleteItem(&item, None)
                        .map_err(|e| format!("DeleteItem failed for {clean}: {e}"))?;
                    queued += 1;
                },
                Err(e) => {
                    if Path::new(&maybe_extended_path(p)).exists() {
                        if !permanent {
                            return Err(
                                "Cannot move path to Recycle Bin; use Shift+Delete".to_string(),
                            );
                        }
                        long_fallback.push(p.clone());
                    } else {
                        return Err(e);
                    }
                }
            }
        }

        if queued > 0 {
            unsafe {
                op.PerformOperations()
                    .map_err(|e| format!("Delete PerformOperations failed: {e}"))?;
                if op.GetAnyOperationsAborted().map(|b| b.as_bool()).unwrap_or(false) {
                    return Err("Delete cancelled".to_string());
                }
            }
        }

        for p in long_fallback {
            let ext = maybe_extended_path(&p);
            let path = Path::new(&ext);
            if path.is_dir() {
                fs::remove_dir_all(path).map_err(|e| format!("Delete failed: {e}"))?;
            } else if path.exists() {
                fs::remove_file(path).map_err(|e| format!("Delete failed: {e}"))?;
            }
        }

        Ok(())
    }

    /// Renames a file or folder via COM `IFileOperation` with `FOF_ALLOWUNDO | FOFX_ADDUNDORECORD`.
    pub fn com_rename_item(hwnd: HWND, old_path: &str, new_name: &str) -> Result<String, String> {
        let clean_name = new_name.trim();
        if clean_name.is_empty() || clean_name.contains(['\\', '/']) {
            return Err("Invalid file name".to_string());
        }
        let old_clean = strip_extended_length_prefix(old_path);
        let old_p = Path::new(&old_clean);
        let Some(parent) = old_p.parent() else {
            return Err("Cannot resolve parent directory".to_string());
        };
        let new_path = parent.join(clean_name);
        let new_path_str = new_path.to_string_lossy().to_string();
        if new_path == old_p {
            return Ok(old_clean);
        }

        let _com = ComScope::enter();
        if old_clean.len() < 255 && new_path_str.len() < 255 {
            if let Ok(item) = shell_item_from_path(&old_clean) {
                let flags = FOF_ALLOWUNDO | FOFX_ADDUNDORECORD | FOF_NOCONFIRMMKDIR | FOF_NOERRORUI;
                let op = create_file_op(hwnd, flags)?;
                let name_w = to_wide(clean_name);
                unsafe {
                    op.RenameItem(&item, PCWSTR(name_w.as_ptr()), None)
                        .map_err(|e| format!("RenameItem failed: {e}"))?;
                    op.PerformOperations()
                        .map_err(|e| format!("Rename failed: {e}"))?;
                    if op.GetAnyOperationsAborted().map(|b| b.as_bool()).unwrap_or(false) {
                        return Err("Rename cancelled".to_string());
                    }
                }
                return Ok(new_path_str);
            }
        }

        fs::rename(
            maybe_extended_path(&old_clean),
            maybe_extended_path(&new_path_str),
        )
        .map_err(|e| format!("Rename failed: {e}"))?;
        Ok(new_path_str)
    }

    /// Creates a unique new folder inside `dir` using COM `IFileOperation::NewItem`.
    pub fn com_new_folder(hwnd: HWND, dir: &str) -> Result<String, String> {
        let dir_clean = strip_extended_length_prefix(dir);
        let base_clean = Path::new(&dir_clean);
        let mut folder_name = "New folder".to_string();
        let mut n = 2usize;
        loop {
            let candidate = base_clean.join(&folder_name);
            let candidate_ext = maybe_extended_path(&candidate.to_string_lossy());
            if !Path::new(&candidate_ext).exists() {
                break;
            }
            folder_name = format!("New folder ({n})");
            n += 1;
        }
        let target_clean = base_clean
            .join(&folder_name)
            .to_string_lossy()
            .to_string();

        let _com = ComScope::enter();
        if target_clean.encode_utf16().count() < 255 {
            if let Ok(parent_item) = shell_item_from_path(&dir_clean) {
                let flags = FOF_ALLOWUNDO | FOFX_ADDUNDORECORD | FOF_NOCONFIRMMKDIR | FOF_NOERRORUI;
                let op = create_file_op(hwnd, flags)?;
                let name_w = to_wide(&folder_name);
                unsafe {
                    op.NewItem(
                        &parent_item,
                        FILE_ATTRIBUTE_DIRECTORY.0,
                        PCWSTR(name_w.as_ptr()),
                        PCWSTR::null(),
                        None,
                    )
                    .map_err(|e| format!("NewItem failed: {e}"))?;
                    op.PerformOperations()
                        .map_err(|e| format!("Create folder failed: {e}"))?;
                    if op.GetAnyOperationsAborted().map(|b| b.as_bool()).unwrap_or(false) {
                        return Err("Create folder cancelled".to_string());
                    }
                }
                return Ok(target_clean);
            }
        }

        fs::create_dir(maybe_extended_path(&target_clean))
            .map_err(|e| format!("Cannot create folder: {e}"))?;
        Ok(target_clean)
    }

    /// Copies or moves `(src_path, dest_full_path)` pairs via COM `IFileOperation`
    /// (`FOF_ALLOWUNDO | FOFX_ADDUNDORECORD`), returning the pairs that completed.
    pub fn com_copy_or_move_pairs(
        hwnd: HWND,
        pairs: &[(String, String)],
        is_move: bool,
    ) -> Result<Vec<(String, String)>, String> {
        if pairs.is_empty() {
            return Ok(Vec::new());
        }
        let _com = ComScope::enter();
        let flags = FOF_ALLOWUNDO
            | FOFX_ADDUNDORECORD
            | FOF_NOCONFIRMATION
            | FOF_NOCONFIRMMKDIR
            | FOF_NOERRORUI;
        let op = create_file_op(hwnd, flags)?;
        let mut com_pairs: Vec<(String, String)> = Vec::new();
        let mut long_pairs: Vec<(String, String)> = Vec::new();

        for (src, dst) in pairs {
            let src_clean = strip_extended_length_prefix(src);
            let dst_clean = strip_extended_length_prefix(dst);
            if !Path::new(&maybe_extended_path(&src_clean)).exists() {
                continue;
            }
            if src_clean.len() >= 255 || dst_clean.len() >= 255 {
                long_pairs.push((src_clean, dst_clean));
                continue;
            }
            let dst_p = Path::new(&dst_clean);
            let Some(dst_parent) = dst_p.parent() else {
                continue;
            };
            let Some(dst_name) = dst_p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let src_item = shell_item_from_path(&src_clean);
            let dst_folder = shell_item_from_path(&dst_parent.to_string_lossy());
            match (src_item, dst_folder) {
                (Ok(si), Ok(df)) => {
                    let name_w = to_wide(dst_name);
                    unsafe {
                        if is_move {
                            op.MoveItem(&si, &df, PCWSTR(name_w.as_ptr()), None)
                                .map_err(|e| format!("MoveItem failed: {e}"))?;
                        } else {
                            op.CopyItem(&si, &df, PCWSTR(name_w.as_ptr()), None)
                                .map_err(|e| format!("CopyItem failed: {e}"))?;
                        }
                    }
                    com_pairs.push((src_clean, dst_clean));
                }
                _ => {
                    long_pairs.push((src_clean, dst_clean));
                }
            }
        }

        if !com_pairs.is_empty() {
            unsafe {
                op.PerformOperations()
                    .map_err(|e| format!("File operation failed: {e}"))?;
                if op.GetAnyOperationsAborted().map(|b| b.as_bool()).unwrap_or(false) {
                    return Err("Operation cancelled".to_string());
                }
            }
        }

        let mut completed = com_pairs;
        for (src, dst) in long_pairs {
            let src_ext = PathBuf::from(maybe_extended_path(&src));
            let dst_ext = PathBuf::from(maybe_extended_path(&dst));
            if is_move {
                if fs::rename(&src_ext, &dst_ext).is_err() {
                    copy_recursive_long(Path::new(&src), Path::new(&dst))?;
                    if src_ext.is_dir() {
                        fs::remove_dir_all(&src_ext).map_err(|e| e.to_string())?;
                    } else {
                        fs::remove_file(&src_ext).map_err(|e| e.to_string())?;
                    }
                }
            } else {
                copy_recursive_long(Path::new(&src), Path::new(&dst))?;
            }
            completed.push((src, dst));
        }

        Ok(completed)
    }

    /// Restores recycled items matching `original_paths` from the Windows Recycle Bin
    /// via `FOLDERID_RecycleBinFolder` and the Shell `"undelete"` verb.
    pub fn restore_from_recycle_bin(
        hwnd: HWND,
        original_paths: &[String],
    ) -> Result<usize, String> {
        if original_paths.is_empty() {
            return Ok(0);
        }
        let _com = ComScope::enter();
        let wanted: Vec<String> = original_paths
            .iter()
            .map(|p| {
                strip_extended_length_prefix(p)
                    .replace('/', "\\")
                    .trim_end_matches('\\')
                    .to_ascii_lowercase()
            })
            .collect();

        let bin_item: IShellItem = unsafe {
            SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)
                .map_err(|e| format!("Cannot open Recycle Bin: {e}"))?
        };
        let enum_items: IEnumShellItems = unsafe {
            bin_item
                .BindToHandler(None, &BHID_EnumItems)
                .map_err(|e| format!("Cannot enumerate Recycle Bin: {e}"))?
        };

        let mut restored = 0usize;
        let mut remaining = wanted;

        loop {
            if remaining.is_empty() {
                break;
            }
            let mut batch: [Option<IShellItem>; 1] = [None];
            let mut fetched = 0u32;
            let hr = unsafe { enum_items.Next(&mut batch, Some(&mut fetched)) };
            if hr.is_err() || fetched == 0 {
                break;
            }
            let Some(item) = batch[0].take() else {
                continue;
            };

            let Ok(item2) = windows::core::Interface::cast::<IShellItem2>(&item) else {
                continue;
            };
            let orig_dir = unsafe {
                match item2.GetString(&PKEY_RECYCLE_DELETED_FROM) {
                    Ok(pw) => take_pwstr(pw),
                    Err(_) => continue,
                }
            };
            let name = unsafe {
                match item
                    .GetDisplayName(SIGDN_PARENTRELATIVEEDITING)
                    .or_else(|_| item.GetDisplayName(SIGDN_NORMALDISPLAY))
                {
                    Ok(pw) => take_pwstr(pw),
                    Err(_) => continue,
                }
            };

            let full = Path::new(&orig_dir)
                .join(&name)
                .to_string_lossy()
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_ascii_lowercase();
            if let Some(pos) = remaining.iter().position(|w| *w == full) {
                if unsafe { invoke_undelete_verb(hwnd, &item) }.is_ok() {
                    restored += 1;
                    remaining.remove(pos);
                }
            }
        }

        if restored == 0 {
            Err("Could not find deleted item(s) in Recycle Bin to restore".to_string())
        } else {
            Ok(restored)
        }
    }

    unsafe fn invoke_undelete_verb(hwnd: HWND, item: &IShellItem) -> Result<(), String> {
        let ctx: IContextMenu = item
            .BindToHandler(None, &BHID_SFUIObject)
            .map_err(|e| format!("BindToHandler(IContextMenu) failed: {e}"))?;
        let menu = CreatePopupMenu().map_err(|e| format!("CreatePopupMenu failed: {e}"))?;
        let res = (|| {
            ctx.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL)
                .map_err(|e| format!("QueryContextMenu failed: {e}"))?;
            let verb = b"undelete\0";
            let ici = CMINVOKECOMMANDINFO {
                cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                fMask: CMIC_MASK_FLAG_NO_UI,
                hwnd,
                lpVerb: PCSTR(verb.as_ptr()),
                lpParameters: PCSTR::null(),
                lpDirectory: PCSTR::null(),
                nShow: SW_SHOWNORMAL.0,
                dwHotKey: 0,
                hIcon: Default::default(),
            };
            ctx.InvokeCommand(&ici)
                .map_err(|e| format!("Restore InvokeCommand failed: {e}"))
        })();
        let _ = DestroyMenu(menu);
        res
    }

    /// Executes an `UndoRecord`, returning `(status_note, optional_select_path)`.
    pub fn execute_undo(hwnd: HWND, record: &UndoRecord) -> Result<(String, Option<String>), String> {
        match &record.action {
            UndoAction::Rename { old_path, new_path } => {
                let old_name = Path::new(old_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .ok_or_else(|| "Invalid original name".to_string())?;
                let restored = com_rename_item(hwnd, new_path, old_name)?;
                Ok((format!("Undid rename -> {old_name}"), Some(restored)))
            }
            UndoAction::NewFolder { path } => {
                com_delete_paths(hwnd, std::slice::from_ref(path), false)?;
                Ok(("Undid new folder (moved to Recycle Bin)".to_string(), None))
            }
            UndoAction::Copy { created_paths } => {
                let existing: Vec<String> = created_paths
                    .iter()
                    .filter(|p| Path::new(&maybe_extended_path(p)).exists())
                    .cloned()
                    .collect();
                if existing.is_empty() {
                    return Err("Copied files no longer exist".to_string());
                }
                let count = existing.len();
                com_delete_paths(hwnd, &existing, false)?;
                Ok((format!("Undid copy ({count} item(s) recycled)"), None))
            }
            UndoAction::Move { items } => {
                let reverse_pairs: Vec<(String, String)> = items
                    .iter()
                    .map(|(orig_src, moved_dst)| (moved_dst.clone(), orig_src.clone()))
                    .collect();
                let done = com_copy_or_move_pairs(hwnd, &reverse_pairs, true)?;
                let first = done.first().map(|(_, dst)| dst.clone());
                Ok((format!("Undid move ({} item(s))", done.len()), first))
            }
            UndoAction::RecycleDelete { original_paths } => {
                let count = restore_from_recycle_bin(hwnd, original_paths)?;
                let first = original_paths.first().cloned();
                Ok((format!("Restored {count} item(s) from Recycle Bin"), first))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_stack_pushes_pops_and_evicts_bounded_capacity() {
        let mut stack = UndoStack::new(3);
        assert!(stack.is_empty());
        assert_eq!(stack.pop(), None);

        stack.push(UndoRecord::new_folder(r"C:\Projects\New folder".into()));
        stack.push(UndoRecord::rename(
            r"C:\Projects\a.txt".into(),
            r"C:\Projects\b.txt".into(),
        ));
        stack.push(UndoRecord::copy(vec![r"C:\Projects\c.txt".into()]));
        assert_eq!(stack.len(), 3);
        assert_eq!(stack.peek_label(), Some("Copy 1 item(s)"));

        // Pushing 4th evicts oldest ("New folder")
        stack.push(UndoRecord::recycle_delete(vec![r"C:\Projects\d.txt".into()]));
        assert_eq!(stack.len(), 3);

        let top = stack.pop().unwrap();
        assert_eq!(
            top.action,
            UndoAction::RecycleDelete {
                original_paths: vec![r"C:\Projects\d.txt".into()]
            }
        );
        assert!(matches!(stack.pop().unwrap().action, UndoAction::Copy { .. }));
        assert!(matches!(
            stack.pop().unwrap().action,
            UndoAction::Rename { .. }
        ));
        assert!(stack.is_empty());
    }

    #[test]
    fn undo_stack_ignores_empty_noop_records() {
        let mut stack = UndoStack::default();
        stack.push(UndoRecord::copy(Vec::new()));
        stack.push(UndoRecord::moved(Vec::new()));
        stack.push(UndoRecord::recycle_delete(Vec::new()));
        stack.push(UndoRecord::rename(r"C:\a.txt".into(), r"C:\a.txt".into()));
        assert!(stack.is_empty());

        stack.push(UndoRecord::moved(vec![(
            r"C:\src\x.txt".into(),
            r"D:\dst\x.txt".into(),
        )]));
        assert_eq!(stack.len(), 1);
        stack.clear();
        assert!(stack.is_empty());
    }
}
