use crate::model::{format_size, FileEntry, IconPixels};
use crate::nav::maybe_extended_path;
use std::borrow::Borrow;
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::hash::Hash;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

pub const MAX_TEXT_PREVIEW_BYTES: usize = 64 * 1024;

/// Bounded LRU cache tracking recency order for O(1) lookup and bounded memory eviction.
#[derive(Debug, Clone)]
pub struct BoundedLruCache<K, V> {
    capacity: usize,
    map: HashMap<K, V>,
    order: VecDeque<K>,
}

impl<K, V> BoundedLruCache<K, V>
where
    K: Eq + Hash + Clone,
{
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            map: HashMap::with_capacity(cap.min(256)),
            order: VecDeque::with_capacity(cap.min(256)),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.map.contains_key(key)
    }

    /// Returns a reference to the value and promotes `key` to most-recently-used.
    pub fn get<Q>(&mut self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        if !self.map.contains_key(key) {
            return None;
        }
        if let Some(pos) = self.order.iter().position(|k| k.borrow() == key) {
            if let Some(k) = self.order.remove(pos) {
                self.order.push_back(k);
            }
        }
        self.map.get(key)
    }

    /// Inserts `key` -> `val` as most-recently-used, returning any evicted `(K, V)` pair.
    pub fn insert(&mut self, key: K, val: V) -> Option<(K, V)> {
        if self.map.contains_key(&key) {
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
            self.order.push_back(key.clone());
            self.map.insert(key, val);
            return None;
        }

        let mut evicted = None;
        if self.map.len() >= self.capacity {
            if let Some(old_k) = self.order.pop_front() {
                if let Some(old_v) = self.map.remove(&old_k) {
                    evicted = Some((old_k, old_v));
                }
            }
        }

        self.order.push_back(key.clone());
        self.map.insert(key, val);
        evicted
    }

    pub fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        if let Some(pos) = self.order.iter().position(|k| k.borrow() == key) {
            self.order.remove(pos);
        }
        self.map.remove(key)
    }

    pub fn retain<F>(&mut self, mut keep: F)
    where
        F: FnMut(&K, &V) -> bool,
    {
        let map = &mut self.map;
        self.order.retain(|k| {
            if let Some(v) = map.get(k) {
                if keep(k, v) {
                    return true;
                }
            }
            false
        });
        let order_ref = &self.order;
        map.retain(|k, _| order_ref.iter().any(|ok| ok == k));
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewKind {
    Text,
    Image,
    Directory,
    Binary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewMetadata {
    pub name: String,
    pub path: String,
    pub type_label: String,
    pub size_str: String,
    pub modified_str: String,
    pub is_dir: bool,
    pub extension: String,
}

impl PreviewMetadata {
    pub fn from_entry(entry: &FileEntry) -> Self {
        Self {
            name: entry.name.clone(),
            path: entry.path.clone(),
            type_label: entry.type_label.clone(),
            size_str: if entry.is_dir {
                "Folder".to_string()
            } else {
                format_size(entry.size)
            },
            modified_str: entry.modified_str.clone(),
            is_dir: entry.is_dir,
            extension: entry.extension.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PreviewData {
    pub request_id: u64,
    pub metadata: PreviewMetadata,
    pub kind: PreviewKind,
    pub text: Option<String>,
    pub text_truncated: bool,
    pub total_bytes: u64,
    pub bitmap_key: String,
    pub image: Option<Arc<IconPixels>>,
}

pub fn is_image_extension(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "ico" | "tif" | "tiff" | "heic" | "avif"
    )
}

pub fn is_text_extension(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "txt"
            | "md"
            | "markdown"
            | "rs"
            | "py"
            | "js"
            | "ts"
            | "tsx"
            | "jsx"
            | "mjs"
            | "cjs"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "c"
            | "cc"
            | "cpp"
            | "h"
            | "hpp"
            | "go"
            | "java"
            | "kt"
            | "swift"
            | "rb"
            | "php"
            | "sh"
            | "bash"
            | "zsh"
            | "ps1"
            | "bat"
            | "cmd"
            | "ini"
            | "cfg"
            | "conf"
            | "log"
            | "sql"
            | "csv"
            | "tsv"
            | "env"
            | "gitignore"
            | "gitattributes"
            | "dockerfile"
            | "makefile"
            | "lock"
    )
}

/// Safely decodes up to `max_bytes` of UTF-8 text without splitting multi-byte codepoints
/// and rejecting binary files containing NUL bytes.
pub fn decode_text_preview(
    bytes: &[u8],
    max_bytes: usize,
    total_file_bytes: u64,
) -> Result<(String, bool), &'static str> {
    let check_len = bytes.len().min(4096);
    if bytes[..check_len].contains(&0) {
        return Err("Binary file");
    }

    let capped = bytes.len() > max_bytes || total_file_bytes > max_bytes as u64;
    let mut end = bytes.len().min(max_bytes);

    // Back up off any partial multi-byte UTF-8 trailing sequence at the cut point.
    if end > 0 && end < bytes.len() {
        while end > 0 && (bytes[end] & 0b1100_0000) == 0b1000_0000 {
            end -= 1;
        }
    } else if end > 0 && capped {
        for back in 0..4.min(end) {
            if std::str::from_utf8(&bytes[..end - back]).is_ok() {
                end -= back;
                break;
            }
        }
    }

    let text = String::from_utf8_lossy(&bytes[..end])
        .replace("\r\n", "\n")
        .replace('\t', "    ");
    Ok((text, capped))
}

pub fn load_text_preview_from_path(
    path: &str,
    max_bytes: usize,
) -> Result<(String, bool, u64), String> {
    let ext_path = maybe_extended_path(path);
    let file = File::open(&ext_path).map_err(|e| format!("Cannot read preview: {e}"))?;
    let total_bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut buf = Vec::with_capacity(max_bytes.min(total_bytes as usize).saturating_add(1));
    file.take((max_bytes + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Cannot read preview: {e}"))?;
    let (text, truncated) = decode_text_preview(&buf, max_bytes, total_bytes)
        .map_err(|e| e.to_string())?;
    Ok((text, truncated, total_bytes.max(buf.len() as u64)))
}

pub fn summarize_directory_entries(path: &str) -> Option<(usize, usize)> {
    let ext_path = maybe_extended_path(path);
    let rd = std::fs::read_dir(Path::new(&ext_path)).ok()?;
    let mut dirs = 0usize;
    let mut files = 0usize;
    for (idx, item) in rd.flatten().enumerate() {
        if idx >= 2000 {
            break;
        }
        if item.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            dirs += 1;
        } else {
            files += 1;
        }
    }
    Some((dirs, files))
}

#[cfg(windows)]
pub mod win {
    use super::*;
    use crate::nav::strip_extended_length_prefix;
    use std::ffi::{c_void, OsStr};
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HWND, LPARAM, SIZE, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF, SIIGBF_BIGGERSIZEOK,
        SIIGBF_RESIZETOFIT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

    pub const WM_EXPLORER_PREVIEW_READY: u32 = WM_APP + 16;

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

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

    pub unsafe fn hbitmap_to_pbgra(hbitmap: HBITMAP) -> Option<IconPixels> {
        let mut bm: BITMAP = zeroed();
        if GetObjectW(
            hbitmap,
            size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut c_void),
        ) == 0
        {
            return None;
        }
        let width = bm.bmWidth.max(0) as u32;
        let height = bm.bmHeight.abs().max(0) as u32;
        if width == 0 || height == 0 {
            return None;
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut buf = vec![0u8; (width * height * 4) as usize];
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let lines = GetDIBits(
            hdc,
            hbitmap,
            0,
            height,
            Some(buf.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(hdc);
        if lines == 0 {
            return None;
        }

        let has_alpha = buf.chunks_exact(4).any(|p| p[3] != 0);
        if !has_alpha {
            for p in buf.chunks_exact_mut(4) {
                p[3] = 255;
            }
        } else {
            let needs_premul = buf
                .chunks_exact(4)
                .any(|p| p[3] < 255 && (p[0] > p[3] || p[1] > p[3] || p[2] > p[3]));
            for p in buf.chunks_exact_mut(4) {
                let a = p[3] as u16;
                if a == 0 {
                    p[0] = 0;
                    p[1] = 0;
                    p[2] = 0;
                } else if needs_premul && a < 255 {
                    p[0] = ((p[0] as u16 * a) / 255) as u8;
                    p[1] = ((p[1] as u16 * a) / 255) as u8;
                    p[2] = ((p[2] as u16 * a) / 255) as u8;
                }
            }
        }

        Some(IconPixels {
            width,
            height,
            bgra: buf,
        })
    }

    pub fn extract_shell_item_image(path: &str, size: i32, flags: SIIGBF) -> Option<IconPixels> {
        let clean = strip_extended_length_prefix(path);
        let wide = to_wide(&clean);
        unsafe {
            let factory: IShellItemImageFactory =
                SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
            let sz = SIZE { cx: size, cy: size };
            let hbitmap: HBITMAP = factory.GetImage(sz, flags).ok()?;
            let px = hbitmap_to_pbgra(hbitmap);
            let _ = DeleteObject(hbitmap);
            px
        }
    }

    /// Loads QuickLook preview content on a background COM STA thread and posts `WM_EXPLORER_PREVIEW_READY`.
    pub fn spawn_preview_load(hwnd: HWND, request_id: u64, entry: FileEntry) {
        let hwnd_raw = hwnd.0 as isize;
        std::thread::spawn(move || {
            let _com = ComScope::enter();
            let metadata = PreviewMetadata::from_entry(&entry);
            let bitmap_key = format!("ql:{}@{}", entry.path.to_ascii_lowercase(), entry.modified_secs);

            let data = if entry.is_dir {
                let text = summarize_directory_entries(&entry.path).map(|(dirs, files)| {
                    format!("Folder contains {dirs} subfolder(s) and {files} file(s).")
                });
                let image = extract_shell_item_image(
                    &entry.path,
                    160,
                    SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK,
                )
                .map(Arc::new);
                PreviewData {
                    request_id,
                    metadata,
                    kind: PreviewKind::Directory,
                    text,
                    text_truncated: false,
                    total_bytes: 0,
                    bitmap_key,
                    image,
                }
            } else if is_image_extension(&entry.extension) {
                let image = extract_shell_item_image(
                    &entry.path,
                    384,
                    SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK,
                )
                .map(Arc::new);
                PreviewData {
                    request_id,
                    metadata,
                    kind: PreviewKind::Image,
                    text: None,
                    text_truncated: false,
                    total_bytes: entry.size,
                    bitmap_key,
                    image,
                }
            } else if is_text_extension(&entry.extension) || entry.size <= 256 * 1024 {
                match load_text_preview_from_path(&entry.path, MAX_TEXT_PREVIEW_BYTES) {
                    Ok((txt, truncated, total)) => PreviewData {
                        request_id,
                        metadata,
                        kind: PreviewKind::Text,
                        text: Some(txt),
                        text_truncated: truncated,
                        total_bytes: total,
                        bitmap_key,
                        image: None,
                    },
                    Err(_) => {
                        let image = extract_shell_item_image(
                            &entry.path,
                            220,
                            SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK,
                        )
                        .map(Arc::new);
                        PreviewData {
                            request_id,
                            metadata,
                            kind: PreviewKind::Binary,
                            text: None,
                            text_truncated: false,
                            total_bytes: entry.size,
                            bitmap_key,
                            image,
                        }
                    }
                }
            } else {
                let image = extract_shell_item_image(
                    &entry.path,
                    256,
                    SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK,
                )
                .map(Arc::new);
                PreviewData {
                    request_id,
                    metadata,
                    kind: PreviewKind::Binary,
                    text: None,
                    text_truncated: false,
                    total_bytes: entry.size,
                    bitmap_key,
                    image,
                }
            };

            let boxed = Box::new(data);
            let ptr = Box::into_raw(boxed);
            unsafe {
                let target_hwnd = HWND(hwnd_raw as *mut c_void);
                if PostMessageW(
                    target_hwnd,
                    WM_EXPLORER_PREVIEW_READY,
                    WPARAM(0),
                    LPARAM(ptr as isize),
                )
                .is_err()
                {
                    drop(Box::from_raw(ptr));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_cache_evicts_least_recently_used_and_promotes_on_get() {
        let mut cache = BoundedLruCache::new(3);
        assert_eq!(cache.insert("a".to_string(), 1), None);
        assert_eq!(cache.insert("b".to_string(), 2), None);
        assert_eq!(cache.insert("c".to_string(), 3), None);
        assert_eq!(cache.len(), 3);

        // Touch "a" so "b" becomes least recently used
        assert_eq!(cache.get("a"), Some(&1));

        let evicted = cache.insert("d".to_string(), 4);
        assert_eq!(evicted, Some(("b".to_string(), 2)));
        assert!(!cache.contains_key("b"));
        assert!(cache.contains_key("a"));
        assert!(cache.contains_key("c"));
        assert!(cache.contains_key("d"));

        // Retain only even values
        cache.retain(|_, v| *v % 2 == 0);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get("d"), Some(&4));
    }

    #[test]
    fn decode_text_preview_truncates_safely_at_utf8_boundary_and_rejects_binary() {
        // Multi-byte UTF-8: '€' is 3 bytes (E2 82 AC)
        let s = "hello€world";
        let bytes = s.as_bytes();
        // Cut right inside '€' (byte index 6 is inside 5..8)
        let (decoded, truncated) = decode_text_preview(bytes, 6, bytes.len() as u64).unwrap();
        assert!(truncated);
        assert_eq!(decoded, "hello");

        let (full, not_trunc) = decode_text_preview(bytes, 64 * 1024, bytes.len() as u64).unwrap();
        assert!(!not_trunc);
        assert_eq!(full, "hello€world");

        let binary = b"ELF\x00\x01\x02";
        assert!(decode_text_preview(binary, 64 * 1024, 6).is_err());
    }

    #[test]
    fn load_text_preview_from_disk_caps_at_limit() {
        let tmp = std::env::temp_dir().join(format!(
            "rust_explorer_preview_test_{}.rs",
            std::process::id()
        ));
        let content = "fn main() {\r\n\tprintln!(\"hi\");\r\n}\r\n".repeat(400);
        std::fs::write(&tmp, &content).unwrap();

        let (txt, truncated, total) =
            load_text_preview_from_path(&tmp.to_string_lossy(), 256).unwrap();
        let _ = std::fs::remove_file(&tmp);

        assert!(truncated);
        assert_eq!(total, content.len() as u64);
        assert!(txt.len() <= 300); // tab expansion may slightly expand 256 bytes of input
        assert!(!txt.contains('\r'));
        assert!(txt.contains("    println!"));
    }

    #[test]
    fn extension_classification_works() {
        assert!(is_image_extension("png"));
        assert!(is_image_extension("webp"));
        assert!(!is_image_extension("rs"));
        assert!(is_text_extension("rs"));
        assert!(is_text_extension("md"));
        assert!(!is_text_extension("exe"));
    }
}
