use std::path::{Path, PathBuf};

const COMPOUND_ARCHIVE_EXTS: &[&str] = &[".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"];
const SIMPLE_ARCHIVE_EXTS: &[&str] = &[
    ".zip", ".7z", ".rar", ".tar", ".tgz", ".tbz2", ".txz", ".tzst", ".cab", ".iso",
];

fn file_name_from_str(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn match_archive_ext(file_name: &str) -> Option<usize> {
    let lower = file_name.to_ascii_lowercase();
    for ext in COMPOUND_ARCHIVE_EXTS.iter().chain(SIMPLE_ARCHIVE_EXTS.iter()) {
        if lower.ends_with(ext) && lower.len() > ext.len() {
            return Some(ext.len());
        }
    }
    None
}

pub fn is_supported_archive(path: &str) -> bool {
    let name = file_name_from_str(path);
    if name.is_empty() {
        return false;
    }
    match_archive_ext(name).is_some()
}

pub fn archive_stem(path: &str) -> String {
    let name = file_name_from_str(path);
    let stem = if let Some(ext_len) = match_archive_ext(name) {
        let cut = name.len().saturating_sub(ext_len);
        if name.is_char_boundary(cut) {
            &name[..cut]
        } else {
            name
        }
    } else if let Some((base, _)) = name.rsplit_once('.') {
        base
    } else {
        name
    };
    let trimmed = stem.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        "extracted".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn default_extract_dir(archive_path: &Path) -> PathBuf {
    let stem = archive_stem(&archive_path.to_string_lossy());
    match archive_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(stem),
        _ => PathBuf::from(stem),
    }
}

pub fn unique_extract_dir(base: &Path) -> PathBuf {
    if !base.exists() {
        return base.to_path_buf();
    }
    let parent = base.parent().unwrap_or_else(|| Path::new(""));
    let name = base
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("extracted");
    for n in 2..=999 {
        let candidate = parent.join(format!("{name} ({n})"));
        if !candidate.exists() {
            return candidate;
        }
    }
    base.to_path_buf()
}

pub fn sanitize_extract_error(stderr: &str) -> String {
    let first_line = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if first_line.is_empty() {
        return "Archive could not be extracted".to_string();
    }
    let stripped = first_line
        .strip_prefix("tar.exe:")
        .or_else(|| first_line.strip_prefix("tar:"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(first_line);
    const MAX_LEN: usize = 120;
    if stripped.chars().count() > MAX_LEN {
        let mut out: String = stripped.chars().take(MAX_LEN - 3).collect();
        out.push_str("...");
        out
    } else {
        stripped.to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    SevenZ,
    TarGz,
}

impl ArchiveFormat {
    pub const fn ext(self) -> &'static str {
        match self {
            ArchiveFormat::Zip => ".zip",
            ArchiveFormat::SevenZ => ".7z",
            ArchiveFormat::TarGz => ".tar.gz",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            ArchiveFormat::Zip => "ZIP",
            ArchiveFormat::SevenZ => "7z",
            ArchiveFormat::TarGz => "TAR.GZ",
        }
    }
}

pub fn default_archive_stem(paths: &[String], single_is_dir: bool, parent_dir: &Path) -> String {
    let raw = if paths.len() == 1 {
        let name = file_name_from_str(&paths[0]);
        if single_is_dir {
            name.to_string()
        } else if is_supported_archive(name) {
            archive_stem(name)
        } else if let Some((base, _)) = name.rsplit_once('.') {
            if !base.is_empty() {
                base.to_string()
            } else {
                name.to_string()
            }
        } else {
            name.to_string()
        }
    } else {
        file_name_from_str(&parent_dir.to_string_lossy()).to_string()
    };
    let trimmed = raw.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        "Archive".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn unique_archive_path(parent_dir: &Path, base_stem: &str, fmt: ArchiveFormat) -> PathBuf {
    let ext = fmt.ext();
    let first = parent_dir.join(format!("{base_stem}{ext}"));
    if !first.exists() {
        return first;
    }
    for n in 2..=999 {
        let candidate = parent_dir.join(format!("{base_stem} ({n}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    first
}

pub fn relative_names_for_archive(paths: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        let name = file_name_from_str(p);
        if !name.is_empty() && !out.iter().any(|existing: &String| existing == name) {
            out.push(name.to_string());
        }
    }
    if out.is_empty() {
        return Err("Compress failed: no items selected".to_string());
    }
    Ok(out)
}

#[cfg(windows)]
pub mod win {
    use super::{
        default_archive_stem, default_extract_dir, relative_names_for_archive,
        sanitize_extract_error, unique_archive_path, unique_extract_dir, ArchiveFormat,
    };
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn tar_executable() -> PathBuf {
        let sys_tar = PathBuf::from(r"C:\Windows\System32\tar.exe");
        if sys_tar.exists() {
            sys_tar
        } else {
            PathBuf::from("tar.exe")
        }
    }

    pub fn extract_archive(archive_path: &str, extract_here: bool) -> Result<String, String> {
        let archive = Path::new(archive_path);
        let (dest_dir, created_new_dir) = if extract_here {
            let parent = archive
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .ok_or_else(|| "Extract failed: no parent folder".to_string())?;
            (parent.to_path_buf(), false)
        } else {
            let dest = unique_extract_dir(&default_extract_dir(archive));
            std::fs::create_dir_all(&dest)
                .map_err(|e| format!("Extract failed: {e}"))?;
            (dest, true)
        };

        let output = Command::new(tar_executable())
            .arg("-xf")
            .arg(archive_path)
            .arg("-C")
            .arg(&dest_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .output();

        match output {
            Ok(out) if out.status.success() => Ok(dest_dir.to_string_lossy().to_string()),
            Ok(out) => {
                if created_new_dir {
                    let _ = std::fs::remove_dir(&dest_dir);
                }
                let stderr = String::from_utf8_lossy(&out.stderr);
                Err(format!("Extract failed: {}", sanitize_extract_error(&stderr)))
            }
            Err(e) => {
                if created_new_dir {
                    let _ = std::fs::remove_dir(&dest_dir);
                }
                Err(format!("Extract failed: {e}"))
            }
        }
    }

    pub fn compress_paths(
        parent_dir: &str,
        paths: &[String],
        single_is_dir: bool,
        fmt: ArchiveFormat,
    ) -> Result<String, String> {
        let rel_names = relative_names_for_archive(paths)?;
        let parent = Path::new(parent_dir);
        let stem = default_archive_stem(paths, single_is_dir, parent);
        let out_path = unique_archive_path(parent, &stem, fmt);

        let output = Command::new(tar_executable())
            .arg("-a")
            .arg("-cf")
            .arg(&out_path)
            .arg("-C")
            .arg(parent_dir)
            .args(&rel_names)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .output();

        match output {
            Ok(out) if out.status.success() => Ok(out_path.to_string_lossy().to_string()),
            Ok(out) => {
                let _ = std::fs::remove_file(&out_path);
                let stderr = String::from_utf8_lossy(&out.stderr);
                Err(format!("Compress failed: {}", sanitize_extract_error(&stderr)))
            }
            Err(e) => {
                let _ = std::fs::remove_file(&out_path);
                Err(format!("Compress failed: {e}"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn recognizes_supported_archives_case_insensitively() {
        let cases = [
            r"C:\Users\me\Downloads\bundle.zip",
            r"C:\data\backup.7z",
            r"D:\media\pack.rar",
            r"C:\tmp\src.tar",
            r"C:\tmp\src.tar.gz",
            r"C:\tmp\src.tgz",
            r"C:\tmp\src.tar.bz2",
            r"C:\tmp\src.tbz2",
            r"C:\tmp\src.tar.xz",
            r"C:\tmp\src.txz",
            r"C:\tmp\src.tar.zst",
            r"C:\tmp\src.tzst",
            r"C:\tmp\driver.cab",
            r"C:\tmp\os.iso",
            r"C:\TMP\UPPER.ZIP",
            r"C:\TMP\UPPER.TAR.GZ",
            "/home/user/archive.tar.xz",
        ];
        for path in cases {
            assert!(is_supported_archive(path), "expected archive: {path}");
        }
    }

    #[test]
    fn rejects_non_archives_and_empty_stems() {
        let cases = [
            r"C:\tmp\notes.txt",
            r"C:\tmp\setup.exe",
            r"C:\tmp\single.gz",
            r"C:\tmp\.zip",
            r"C:\tmp\.tar.gz",
            r"C:\tmp\folder\",
            "",
        ];
        for path in cases {
            assert!(!is_supported_archive(path), "expected non-archive: {path}");
        }
    }

    #[test]
    fn computes_archive_stem_for_single_and_compound_extensions() {
        assert_eq!(archive_stem(r"C:\Downloads\pack.7z"), "pack");
        assert_eq!(archive_stem(r"C:\Downloads\backup.TAR.GZ"), "backup");
        assert_eq!(archive_stem(r"C:\Downloads\my.app.v2.zip"), "my.app.v2");
        assert_eq!(archive_stem(r"C:\Downloads\logs.tar.zst"), "logs");
        assert_eq!(archive_stem(r"C:\Downloads\.zip"), "extracted");
    }

    #[test]
    fn unique_extract_dir_appends_collision_suffix() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rust_explorer_archive_test_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();

        let base = root.join("demo");
        assert_eq!(unique_extract_dir(&base), base);

        std::fs::create_dir_all(&base).unwrap();
        assert_eq!(unique_extract_dir(&base), root.join("demo (2)"));

        std::fs::create_dir_all(root.join("demo (2)")).unwrap();
        assert_eq!(unique_extract_dir(&base), root.join("demo (3)"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sanitize_extract_error_strips_prefix_and_truncates() {
        assert_eq!(
            sanitize_extract_error("tar.exe: Error opening archive: Damaged zip\nmore details"),
            "Error opening archive: Damaged zip"
        );
        assert_eq!(sanitize_extract_error("   \n  "), "Archive could not be extracted");
        let long = format!("tar: {}", "x".repeat(160));
        let cleaned = sanitize_extract_error(&long);
        assert_eq!(cleaned.chars().count(), 120);
        assert!(cleaned.ends_with("..."));
    }

    #[test]
    fn default_archive_stem_and_relative_names_work() {
        let parent = Path::new(r"C:\Users\me\Projects");
        assert_eq!(
            default_archive_stem(&[r"C:\Users\me\Projects\report.pdf".into()], false, parent),
            "report"
        );
        assert_eq!(
            default_archive_stem(&[r"C:\Users\me\Projects\src.v2".into()], true, parent),
            "src.v2"
        );
        assert_eq!(
            default_archive_stem(
                &[
                    r"C:\Users\me\Projects\a.txt".into(),
                    r"C:\Users\me\Projects\b.txt".into(),
                ],
                false,
                parent,
            ),
            "Projects"
        );
        assert_eq!(
            default_archive_stem(
                &[r"C:\a.txt".into(), r"C:\b.txt".into()],
                false,
                Path::new(""),
            ),
            "Archive"
        );

        let names = relative_names_for_archive(&[
            r"C:\dir\one.txt".into(),
            "/unix/two.txt".into(),
            r"C:\dir\one.txt".into(),
        ])
        .unwrap();
        assert_eq!(names, vec!["one.txt", "two.txt"]);
        assert!(relative_names_for_archive(&[]).is_err());
    }

    #[test]
    fn unique_archive_path_handles_collisions() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rust_explorer_compress_test_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();

        let first = unique_archive_path(&root, "pack", ArchiveFormat::Zip);
        assert_eq!(first, root.join("pack.zip"));
        std::fs::write(&first, b"x").unwrap();
        assert_eq!(
            unique_archive_path(&root, "pack", ArchiveFormat::Zip),
            root.join("pack (2).zip")
        );

        let tgz = unique_archive_path(&root, "backup", ArchiveFormat::TarGz);
        assert_eq!(tgz, root.join("backup.tar.gz"));
        std::fs::write(&tgz, b"x").unwrap();
        assert_eq!(
            unique_archive_path(&root, "backup", ArchiveFormat::TarGz),
            root.join("backup (2).tar.gz")
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
