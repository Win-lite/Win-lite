use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

fn default_true() -> bool {
    true
}

fn default_height() -> i32 {
    48
}

fn default_max_promoted_tray_icons() -> usize {
    5
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrayMode {
    #[default]
    Hybrid,
    NativeOverflow,
    Server,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskbarPosition {
    Bottom,
    Top,
}

impl Default for TaskbarPosition {
    fn default() -> Self {
        Self::Bottom
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppAlignment {
    Center,
    Left,
}

impl Default for AppAlignment {
    fn default() -> Self {
        Self::Center
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(default = "default_height")]
    pub height_px: i32,
    #[serde(default)]
    pub position: TaskbarPosition,
    #[serde(default)]
    pub alignment: AppAlignment,
    #[serde(default = "default_true")]
    pub hide_native_taskbar: bool,
    #[serde(default = "default_true")]
    pub show_task_view: bool,
    #[serde(default = "default_true")]
    pub show_tray_chevron: bool,
    #[serde(default)]
    pub show_keyboard_layout: bool,
    #[serde(default)]
    pub use_24h_clock: bool,
    #[serde(default)]
    pub show_clock_seconds: bool,
    #[serde(default = "default_true")]
    pub enable_osd: bool,
    #[serde(default = "default_true")]
    pub freeze_widgets: bool,
    #[serde(default)]
    pub freeze_shell_experience_host: bool,
    #[serde(default = "default_true")]
    pub auto_hide_on_fullscreen: bool,
    #[serde(default = "default_true")]
    pub multi_monitor: bool,
    #[serde(default)]
    pub custom_explorer: String,
    #[serde(default)]
    pub custom_quicksearch: String,
    #[serde(default)]
    pub tray_mode: TrayMode,
    #[serde(default = "default_true")]
    pub show_promoted_tray_icons: bool,
    #[serde(default = "default_max_promoted_tray_icons")]
    pub max_promoted_tray_icons: usize,
    #[serde(default = "default_true")]
    pub smooth_animations: bool,
    #[serde(default = "default_true")]
    pub show_tooltips: bool,
    #[serde(default = "default_true")]
    pub show_media_player: bool,
    #[serde(default = "default_true")]
    pub replace_task_view: bool,
    #[serde(default = "default_true")]
    pub replace_alt_tab: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            height_px: default_height(),
            position: TaskbarPosition::Bottom,
            alignment: AppAlignment::Center,
            hide_native_taskbar: true,
            show_task_view: true,
            show_tray_chevron: true,
            show_keyboard_layout: false,
            use_24h_clock: false,
            show_clock_seconds: false,
            enable_osd: true,
            freeze_widgets: true,
            freeze_shell_experience_host: false,
            auto_hide_on_fullscreen: true,
            multi_monitor: true,
            custom_explorer: String::new(),
            custom_quicksearch: String::new(),
            tray_mode: TrayMode::Hybrid,
            show_promoted_tray_icons: true,
            max_promoted_tray_icons: default_max_promoted_tray_icons(),
            smooth_animations: true,
            show_tooltips: true,
            show_media_player: true,
            replace_task_view: true,
            replace_alt_tab: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedApp {
    pub id: String,
    pub name: String,
    pub target: String,
    #[serde(default)]
    pub args: String,
    #[serde(default)]
    pub icon_path: String,
    #[serde(default)]
    pub aumid: Option<String>,
}

impl Config {
    pub fn data_dir() -> PathBuf {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("rust-taskbar");
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".config").join("rust-taskbar");
        }
        std::env::temp_dir().join("rust-taskbar")
    }

    pub fn config_path() -> PathBuf {
        Self::data_dir().join("config.toml")
    }

    pub fn pinned_path() -> PathBuf {
        Self::data_dir().join("pinned.json")
    }

    pub fn tray_prefs_path() -> PathBuf {
        Self::data_dir().join("tray_prefs.json")
    }

    pub fn load_or_create() -> Self {
        let dir = Self::data_dir();
        let _ = fs::create_dir_all(&dir);
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = toml::from_str::<Config>(&raw) {
                cfg.height_px = cfg.height_px.clamp(36, 72);
                cfg.max_promoted_tray_icons = cfg.max_promoted_tray_icons.min(10);
                return cfg;
            }
        }
        let cfg = Self::default();
        cfg.save();
        cfg
    }

    pub fn save(&self) {
        let dir = Self::data_dir();
        let _ = fs::create_dir_all(&dir);
        if let Ok(serialized) = toml::to_string_pretty(self) {
            let header = "# Rust Taskbar configuration\n\
                          # position: \"bottom\" or \"top\"\n\
                          # alignment: \"center\" or \"left\"\n\
                          # freeze_widgets: suspends Windows Widgets (widgets.exe / widgetservice.exe)\n\
                          # freeze_shell_experience_host: optional; leave false if using native tray fallback\n\n";
            let _ = fs::write(Self::config_path(), format!("{header}{serialized}"));
        }
    }

    pub fn resolved_rust_explorer(&self) -> Option<String> {
        resolve_companion_bin(&self.custom_explorer, "rust-explorer.exe")
    }

    pub fn resolved_quicksearch(&self) -> Option<String> {
        resolve_companion_bin(&self.custom_quicksearch, "quicksearch.exe")
    }
}

fn resolve_companion_bin(override_path: &str, exe_name: &str) -> Option<String> {
    let trimmed = override_path.trim().trim_matches('"');
    if !trimmed.is_empty() && Path::new(trimmed).is_file() {
        return Some(trimmed.to_string());
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(exe_name);
            if sibling.is_file() {
                return Some(sibling.to_string_lossy().into_owned());
            }
        }
    }
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let suite_bin = PathBuf::from(local_app_data)
            .join("WinLite")
            .join("bin")
            .join(exe_name);
        if suite_bin.is_file() {
            return Some(suite_bin.to_string_lossy().into_owned());
        }
    }
    None
}

/// Splits a Win32 relaunch command line (e.g. `"C:\Path\app.exe" --flag=1`) into `(target, args)`.
pub fn parse_relaunch_command(cmd: &str) -> Option<(String, String)> {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        let target = rest[..end].trim();
        if target.is_empty() {
            return None;
        }
        let args = rest[end + 1..].trim();
        return Some((target.to_string(), args.to_string()));
    }
    if let Some(ws) = trimmed.find(char::is_whitespace) {
        let target = trimmed[..ws].trim();
        if target.is_empty() {
            return None;
        }
        let args = trimmed[ws..].trim();
        Some((target.to_string(), args.to_string()))
    } else {
        Some((trimmed.to_string(), String::new()))
    }
}

/// Normalizes a `PKEY_AppUserModel_RelaunchIconResource` value (strips quotes and trailing `,idx`).
pub fn clean_icon_resource(res: &str) -> Option<String> {
    let trimmed = res.trim().trim_matches('"');
    if trimmed.is_empty() || trimmed.starts_with('@') {
        return None;
    }
    let path = match trimmed.rsplit_once(',') {
        Some((prefix, idx)) if idx.trim().parse::<i32>().is_ok() => prefix.trim().trim_matches('"'),
        _ => trimmed,
    };
    if path.is_empty() {
        None
    } else {
        Some(path.to_string())
    }
}

/// Extracts the value of `--app-id=<id>` from Chromium command-line arguments.
pub fn extract_chromium_app_id(args: &str) -> Option<String> {
    let low = args.to_ascii_lowercase();
    let idx = low.find("--app-id=")?;
    let rest = &args[idx + "--app-id=".len()..];
    let rest = rest.trim_start().trim_start_matches(['"', '\'']);
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '"' || c == '\'')
        .unwrap_or(rest.len());
    let id = rest[..end].trim().to_ascii_lowercase();
    if id.is_empty() {
        None
    } else {
        Some(id)
    }
}

/// Returns `true` when an AUMID identifies a Chromium-installed web app (PWA / shortcut app).
pub fn is_chromium_web_app_aumid(aumid: &str) -> bool {
    aumid.to_ascii_lowercase().contains("_crx_")
}

/// Normalizes an executable path, shortcut target, URI, or AUMID into a stable matching key so
/// open windows merge cleanly into their pinned taskbar slot.
pub fn canonical_app_key(path_or_target: &str, aumid: Option<&str>) -> String {
    canonical_app_key_with_args(path_or_target, "", aumid)
}

/// Normalizes an executable path, launch arguments, URI, or AUMID into a stable matching key,
/// keeping Chromium web apps (PWAs) distinct from their host browser executable.
pub fn canonical_app_key_with_args(
    path_or_target: &str,
    args: &str,
    aumid: Option<&str>,
) -> String {
    let trimmed = path_or_target.trim().trim_matches('"');
    let low_target = trimmed.to_ascii_lowercase();
    let low_args = args.to_ascii_lowercase();

    if let Some(id) = aumid.map(str::trim).filter(|s| !s.is_empty()) {
        let low = id.to_ascii_lowercase();
        if low.contains("immersivecontrolpanel") {
            return "settings".to_string();
        }
        if low.contains("windowsterminal") {
            return "wt".to_string();
        }
        if is_chromium_web_app_aumid(&low) {
            return low;
        }
        if low.contains('!') {
            if let Some(pkg) = low.split('!').next() {
                if let Some(name) = pkg.split('_').next() {
                    if !name.is_empty() {
                        return name.to_string();
                    }
                }
            }
            return low;
        }
        if low_target.is_empty()
            || low_target.ends_with("_proxy.exe")
            || low_args.contains("--app-id=")
            || low_args.contains("--app=")
        {
            return low;
        }
    }

    if let Some(app_id) = extract_chromium_app_id(args) {
        let file_part = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
        let stem = file_part
            .strip_suffix(".exe")
            .or_else(|| file_part.strip_suffix(".EXE"))
            .unwrap_or(file_part)
            .trim()
            .to_ascii_lowercase();
        let prefix = match stem.as_str() {
            "chrome_proxy" | "chrome" => "chrome",
            "msedge_proxy" | "msedge" => "msedge",
            "brave_proxy" | "brave" => "brave",
            other => other,
        };
        if !prefix.is_empty() {
            return format!("{prefix}._crx_{app_id}");
        }
    }

    let low = low_target;
    if low.is_empty() {
        return String::new();
    }
    if low.starts_with("ms-settings:") || low.contains("systemsettings.exe") {
        return "settings".to_string();
    }
    if low.contains("rust-explorer")
        || low.contains("rust explorer")
        || low.contains("file explorer")
        || low.ends_with("\\explorer.exe")
        || low == "explorer.exe"
    {
        return "rust-explorer".to_string();
    }
    if low.contains("quicksearch") {
        return "quicksearch".to_string();
    }

    let file_part = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    let stem = file_part
        .strip_suffix(".exe")
        .or_else(|| file_part.strip_suffix(".EXE"))
        .or_else(|| file_part.strip_suffix(".lnk"))
        .or_else(|| file_part.strip_suffix(".LNK"))
        .unwrap_or(file_part);

    let mut clean = stem.trim().to_ascii_lowercase();
    if clean == "windowsterminal" {
        clean = "wt".to_string();
    } else if clean == "code" {
        clean = "code".to_string();
    } else if clean == "applicationframehost" {
        clean = "uwp-frame".to_string();
    }
    clean
}

/// Windows User Pinned TaskBar shortcut directory.
pub fn windows_user_pinned_dir() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    Some(
        PathBuf::from(appdata)
            .join("Microsoft")
            .join("Internet Explorer")
            .join("Quick Launch")
            .join("User Pinned")
            .join("TaskBar"),
    )
}

/// Discovers `.lnk` shortcuts in a pinned taskbar directory, sorting Explorer first, Settings second,
/// then remaining pins alphabetically.
pub fn discover_default_pins_from_dir(dir: &Path) -> Vec<PinnedApp> {
    let mut pins = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return pins;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let is_lnk = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("lnk"))
            .unwrap_or(false);
        if !is_lnk {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if stem.eq_ignore_ascii_case("rust taskbar") || stem.eq_ignore_ascii_case("rust-taskbar") {
            continue;
        }
        let full = path.to_string_lossy().into_owned();
        let id = canonical_app_key(&full, None);
        pins.push(PinnedApp {
            id,
            name: stem.to_string(),
            target: full.clone(),
            args: String::new(),
            icon_path: full,
            aumid: None,
        });
    }

    pins.sort_by_key(|p| {
        let lower = p.name.to_ascii_lowercase();
        let prio = if lower.contains("explorer") {
            0
        } else if lower.contains("settings") {
            1
        } else {
            2
        };
        (prio, lower)
    });
    pins
}

pub fn builtin_fallback_pins() -> Vec<PinnedApp> {
    let explorer_bin = Config::default()
        .resolved_rust_explorer()
        .unwrap_or_else(|| "C:\\Windows\\explorer.exe".to_string());
    vec![
        PinnedApp {
            id: "rust-explorer".into(),
            name: "Rust Explorer".into(),
            target: explorer_bin.clone(),
            args: String::new(),
            icon_path: explorer_bin,
            aumid: None,
        },
        PinnedApp {
            id: "settings".into(),
            name: "Settings".into(),
            target: "ms-settings:".into(),
            args: String::new(),
            icon_path: String::new(),
            aumid: Some("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel".into()),
        },
        PinnedApp {
            id: "wt".into(),
            name: "Terminal".into(),
            target: "wt.exe".into(),
            args: String::new(),
            icon_path: String::new(),
            aumid: Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into()),
        },
    ]
}

fn pin_path_score(pin: &PinnedApp) -> u8 {
    let mut score = 0u8;
    if !pin.icon_path.trim().is_empty() {
        score += 1;
    }
    if pin.target.contains('\\') || pin.target.contains('/') {
        score += 2;
    }
    if Path::new(&pin.target).is_file() {
        score += 4;
    }
    score
}

/// Deduplicates pinned apps by normalized `id`, keeping the first position and upgrading its
/// target/icon/name if a later duplicate carries a richer resolved path.
pub fn deduplicate_pins(pins: &mut Vec<PinnedApp>) -> bool {
    let orig_len = pins.len();
    let mut deduped: Vec<PinnedApp> = Vec::with_capacity(orig_len);
    for mut pin in pins.drain(..) {
        let norm_id = canonical_app_key_with_args(&pin.target, &pin.args, pin.aumid.as_deref());
        if !norm_id.is_empty() {
            pin.id = norm_id;
        }
        if let Some(existing) = deduped.iter_mut().find(|p| p.id == pin.id) {
            if pin_path_score(&pin) > pin_path_score(existing) {
                *existing = pin;
            }
        } else {
            deduped.push(pin);
        }
    }
    let changed = deduped.len() != orig_len;
    *pins = deduped;
    changed
}

pub fn load_pinned() -> Vec<PinnedApp> {
    let path = Config::pinned_path();
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(pins) = serde_json::from_str::<Vec<PinnedApp>>(&raw) {
            if !pins.is_empty() {
                return pins;
            }
        }
    }

    let mut discovered = windows_user_pinned_dir()
        .map(|d| discover_default_pins_from_dir(&d))
        .unwrap_or_default();

    if !discovered.iter().any(|p| p.id == "rust-explorer") {
        discovered.insert(0, builtin_fallback_pins().remove(0));
    }
    if !discovered.iter().any(|p| p.id == "settings") {
        discovered.insert(1.min(discovered.len()), builtin_fallback_pins().remove(1));
    }

    if discovered.is_empty() {
        discovered = builtin_fallback_pins();
    }
    save_pinned(&discovered);
    discovered
}

pub fn save_pinned(pins: &[PinnedApp]) {
    let dir = Config::data_dir();
    let _ = fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(pins) {
        let _ = fs::write(Config::pinned_path(), json);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrayPrefs {
    #[serde(default)]
    pub promoted_keys: Vec<String>,
    #[serde(default)]
    pub hidden_keys: Vec<String>,
}

impl TrayPrefs {
    fn norm_key(key: &str) -> String {
        key.trim().to_ascii_lowercase()
    }

    pub fn set_promoted(&mut self, key: &str, promoted: bool) {
        let norm = Self::norm_key(key);
        if norm.is_empty() {
            return;
        }
        self.promoted_keys.retain(|k| Self::norm_key(k) != norm);
        self.hidden_keys.retain(|k| Self::norm_key(k) != norm);
        if promoted {
            self.promoted_keys.push(norm);
        } else {
            self.hidden_keys.push(norm);
        }
    }

    pub fn is_promoted_override(&self, key: &str) -> Option<bool> {
        let norm = Self::norm_key(key);
        if norm.is_empty() {
            return None;
        }
        if self.promoted_keys.iter().any(|k| Self::norm_key(k) == norm) {
            return Some(true);
        }
        if self.hidden_keys.iter().any(|k| Self::norm_key(k) == norm) {
            return Some(false);
        }
        None
    }
}

pub fn load_tray_prefs() -> TrayPrefs {
    let path = Config::tray_prefs_path();
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(prefs) = serde_json::from_str::<TrayPrefs>(&raw) {
            return prefs;
        }
    }
    TrayPrefs::default()
}

pub fn save_tray_prefs(prefs: &TrayPrefs) {
    let dir = Config::data_dir();
    let _ = fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(prefs) {
        let _ = fs::write(Config::tray_prefs_path(), json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn canonical_app_key_normalizes_paths_and_aumids() {
        assert_eq!(
            canonical_app_key(r"C:\Program Files\Google\Chrome\Application\chrome.exe", None),
            "chrome"
        );
        assert_eq!(
            canonical_app_key(r"C:\WinLite\bin\rust-explorer.exe", None),
            "rust-explorer"
        );
        assert_eq!(
            canonical_app_key(r"C:\Windows\explorer.exe", None),
            "rust-explorer"
        );
        assert_eq!(
            canonical_app_key(
                r"C:\Users\alice\AppData\Roaming\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\Rust Explorer.lnk",
                None
            ),
            "rust-explorer"
        );
        assert_eq!(canonical_app_key("ms-settings:display", None), "settings");
        assert_eq!(
            canonical_app_key(
                "something",
                Some("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel")
            ),
            "settings"
        );
        assert_eq!(
            canonical_app_key(
                "ignored",
                Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App")
            ),
            "wt"
        );
    }

    #[test]
    fn discovers_and_sorts_pins_from_temp_dir() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp = std::env::temp_dir().join(format!("rust-taskbar-pins-{nanos}"));
        fs::create_dir_all(&tmp).unwrap();
        for name in [
            "Notion.lnk",
            "Rust Explorer.lnk",
            "Google Chrome.lnk",
            "Settings.lnk",
            "non_shortcut.txt",
        ] {
            fs::write(tmp.join(name), b"dummy").unwrap();
        }

        let pins = discover_default_pins_from_dir(&tmp);
        let _ = fs::remove_dir_all(&tmp);

        assert_eq!(pins.len(), 4);
        assert_eq!(pins[0].name, "Rust Explorer");
        assert_eq!(pins[1].name, "Settings");
        assert_eq!(pins[2].name, "Google Chrome");
        assert_eq!(pins[3].name, "Notion");
    }

    #[test]
    fn config_roundtrip_toml_preserves_settings() {
        let mut cfg = Config::default();
        cfg.position = TaskbarPosition::Top;
        cfg.alignment = AppAlignment::Left;
        cfg.use_24h_clock = true;
        cfg.height_px = 44;

        let raw = toml::to_string_pretty(&cfg).unwrap();
        let parsed: Config = toml::from_str(&raw).unwrap();
        assert_eq!(parsed.position, TaskbarPosition::Top);
        assert_eq!(parsed.alignment, AppAlignment::Left);
        assert!(parsed.use_24h_clock);
        assert_eq!(parsed.height_px, 44);
    }

    #[test]
    fn fallback_pins_include_explorer_and_settings() {
        let pins = builtin_fallback_pins();
        assert!(pins.iter().any(|p| p.id == "rust-explorer"));
        assert!(pins.iter().any(|p| p.id == "settings"));
    }

    #[test]
    fn deduplicate_pins_merges_duplicate_explorer_entries() {
        let mut pins = vec![
            PinnedApp {
                id: "rust-explorer".into(),
                name: "File Explorer".into(),
                target: "explorer.exe".into(),
                args: String::new(),
                icon_path: String::new(),
                aumid: None,
            },
            PinnedApp {
                id: "settings".into(),
                name: "Settings".into(),
                target: "ms-settings:".into(),
                args: String::new(),
                icon_path: String::new(),
                aumid: None,
            },
            PinnedApp {
                id: "rust explorer".into(),
                name: "Rust Explorer".into(),
                target: r"C:\Users\alice\AppData\Roaming\...\Rust Explorer.lnk".into(),
                args: String::new(),
                icon_path: r"C:\Users\alice\AppData\Roaming\...\Rust Explorer.lnk".into(),
                aumid: None,
            },
        ];
        assert!(deduplicate_pins(&mut pins));
        assert_eq!(pins.len(), 2);
        assert_eq!(pins[0].id, "rust-explorer");
        assert_eq!(pins[0].name, "Rust Explorer");
        assert!(pins[0].icon_path.ends_with("Rust Explorer.lnk"));
    }

    #[test]
    fn config_roundtrip_preserves_new_tray_and_anim_fields() {
        let mut cfg = Config::default();
        assert_eq!(cfg.tray_mode, TrayMode::Hybrid);
        assert!(cfg.show_promoted_tray_icons);
        assert_eq!(cfg.max_promoted_tray_icons, 5);
        assert!(cfg.smooth_animations);
        assert!(cfg.show_tooltips);

        cfg.tray_mode = TrayMode::NativeOverflow;
        cfg.show_promoted_tray_icons = false;
        cfg.max_promoted_tray_icons = 8;
        cfg.smooth_animations = false;
        cfg.show_tooltips = false;

        let raw = toml::to_string_pretty(&cfg).unwrap();
        assert!(raw.contains("native_overflow"));
        let parsed: Config = toml::from_str(&raw).unwrap();
        assert_eq!(parsed.tray_mode, TrayMode::NativeOverflow);
        assert!(!parsed.show_promoted_tray_icons);
        assert_eq!(parsed.max_promoted_tray_icons, 8);
        assert!(!parsed.smooth_animations);
        assert!(!parsed.show_tooltips);

        // Legacy TOML missing new fields falls back to defaults.
        let legacy: Config = toml::from_str("height_px = 48\n").unwrap();
        assert_eq!(legacy.tray_mode, TrayMode::Hybrid);
        assert!(legacy.show_promoted_tray_icons);
        assert_eq!(legacy.max_promoted_tray_icons, 5);
        assert!(legacy.smooth_animations);
        assert!(legacy.show_tooltips);
    }

    #[test]
    fn tray_prefs_overrides_are_case_insensitive_and_mutually_exclusive() {
        let mut prefs = TrayPrefs::default();
        assert_eq!(prefs.is_promoted_override("Discord"), None);

        prefs.set_promoted("Discord", true);
        assert_eq!(prefs.is_promoted_override("discord"), Some(true));
        assert_eq!(prefs.promoted_keys.len(), 1);
        assert!(prefs.hidden_keys.is_empty());

        prefs.set_promoted("DISCORD", false);
        assert_eq!(prefs.is_promoted_override("discord"), Some(false));
        assert!(prefs.promoted_keys.is_empty());
        assert_eq!(prefs.hidden_keys.len(), 1);

        prefs.set_promoted("  ", true);
        assert_eq!(prefs.hidden_keys.len(), 1);
    }

    #[test]
    fn chromium_web_apps_stay_distinct_from_browser_and_each_other() {
        let chrome_exe = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        let chrome_proxy = r"C:\Program Files\Google\Chrome\Application\chrome_proxy.exe";

        assert_eq!(canonical_app_key(chrome_exe, None), "chrome");
        assert_eq!(canonical_app_key(chrome_exe, Some("Chrome")), "chrome");
        assert_eq!(
            canonical_app_key(chrome_exe, Some("Chrome._crx_abcdefghijklmnop")),
            "chrome._crx_abcdefghijklmnop"
        );
        assert_eq!(
            canonical_app_key(chrome_proxy, Some("Chrome._crx_abcdefghijklmnop")),
            "chrome._crx_abcdefghijklmnop"
        );
        assert_eq!(
            canonical_app_key_with_args(
                chrome_proxy,
                "--profile-directory=Default --app-id=abcdefghijklmnop",
                None
            ),
            "chrome._crx_abcdefghijklmnop"
        );
        assert_eq!(
            canonical_app_key_with_args(
                chrome_proxy,
                "--profile-directory=Default --app-id=zyxwvutsrqponmlk",
                None
            ),
            "chrome._crx_zyxwvutsrqponmlk"
        );
        assert_eq!(
            canonical_app_key_with_args(
                chrome_exe,
                "--app=https://example.com",
                Some("Chrome.CustomWebApp")
            ),
            "chrome.customwebapp"
        );
        assert_eq!(
            canonical_app_key(
                r"C:\Program Files\Microsoft VS Code\Code.exe",
                Some("Microsoft.VisualStudioCode")
            ),
            "code"
        );

        let mut pins = vec![
            PinnedApp {
                id: "chrome".into(),
                name: "Chrome".into(),
                target: chrome_exe.into(),
                args: String::new(),
                icon_path: String::new(),
                aumid: Some("Chrome".into()),
            },
            PinnedApp {
                id: "chrome_proxy".into(),
                name: "Web App A".into(),
                target: chrome_proxy.into(),
                args: "--app-id=abcdefghijklmnop".into(),
                icon_path: String::new(),
                aumid: Some("Chrome._crx_abcdefghijklmnop".into()),
            },
            PinnedApp {
                id: "chrome_proxy".into(),
                name: "Web App B".into(),
                target: chrome_proxy.into(),
                args: "--app-id=zyxwvutsrqponmlk".into(),
                icon_path: String::new(),
                aumid: Some("Chrome._crx_zyxwvutsrqponmlk".into()),
            },
        ];
        assert!(!deduplicate_pins(&mut pins));
        assert_eq!(pins.len(), 3);
        assert_eq!(pins[0].id, "chrome");
        assert_eq!(pins[1].id, "chrome._crx_abcdefghijklmnop");
        assert_eq!(pins[2].id, "chrome._crx_zyxwvutsrqponmlk");
    }

    #[test]
    fn parse_relaunch_and_icon_resource_handle_quotes_and_index() {
        assert_eq!(
            parse_relaunch_command(
                r#""C:\Program Files\Google\Chrome\Application\chrome_proxy.exe" --app-id=abc123"#
            ),
            Some((
                r"C:\Program Files\Google\Chrome\Application\chrome_proxy.exe".to_string(),
                "--app-id=abc123".to_string()
            ))
        );
        assert_eq!(
            parse_relaunch_command(r"C:\Tools\app.exe --flag"),
            Some((r"C:\Tools\app.exe".to_string(), "--flag".to_string()))
        );
        assert_eq!(parse_relaunch_command("   "), None);

        assert_eq!(
            clean_icon_resource(r#""C:\Apps\icon.ico",0"#),
            Some(r"C:\Apps\icon.ico".to_string())
        );
        assert_eq!(
            clean_icon_resource(r"C:\Apps\app.exe,-101"),
            Some(r"C:\Apps\app.exe".to_string())
        );
        assert_eq!(clean_icon_resource("@shell32.dll,-123"), None);
    }

    #[test]
    fn config_defaults_and_roundtrips_replace_alt_tab() {
        let cfg = Config::default();
        assert!(cfg.replace_task_view);
        assert!(cfg.replace_alt_tab);
        let parsed_empty: Config = toml::from_str("").expect("empty toml parses");
        assert!(parsed_empty.replace_alt_tab);
        let mut custom = cfg.clone();
        custom.replace_alt_tab = false;
        let encoded = toml::to_string(&custom).expect("serialize");
        let decoded: Config = toml::from_str(&encoded).expect("deserialize");
        assert!(!decoded.replace_alt_tab);
    }
}
