use crate::config::PinnedApp;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowEntry {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub exe_path: String,
    pub app_key: String,
    pub aumid: Option<String>,
    pub display_name: Option<String>,
    pub relaunch_cmd: Option<String>,
    pub relaunch_icon: Option<String>,
    pub is_minimized: bool,
    pub is_active: bool,
    pub is_flashing: bool,
    pub monitor_id: isize,
    pub desktop_id: Option<[u8; 16]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualDesktopInfo {
    pub id: [u8; 16],
    pub index: usize,
    pub name: String,
    pub is_current: bool,
    pub window_count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VirtualDesktopSnapshot {
    pub desktops: Vec<VirtualDesktopInfo>,
    pub current_idx: usize,
}

/// Splits a raw Windows `VirtualDesktopIDs` `REG_BINARY` blob into 16-byte GUID arrays.
pub fn parse_virtual_desktop_ids(bytes: &[u8]) -> Vec<[u8; 16]> {
    bytes
        .chunks_exact(16)
        .map(|chunk| {
            let mut arr = [0u8; 16];
            arr.copy_from_slice(chunk);
            arr
        })
        .collect()
}

/// Formats a Windows little-endian binary GUID as `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`.
pub fn format_guid_braced(bytes: &[u8; 16]) -> String {
    let d1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let d2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let d3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        d1, d2, d3, bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14],
        bytes[15]
    )
}

/// Returns `true` for the native Windows Task View overlay (NOT `Alt+Tab` "Task Switching").
pub fn is_native_task_view_window(class_name: &str, title: &str) -> bool {
    if class_name == "MultitaskingViewFrame" {
        return true;
    }
    class_name == "XamlExplorerHostIslandWindow" && title.trim().eq_ignore_ascii_case("Task View")
}

/// Returns `true` for the native Windows `Alt+Tab` switcher overlay (fallback safety net).
pub fn is_native_alt_tab_window(class_name: &str, title: &str) -> bool {
    if matches!(class_name, "TaskSwitcherWnd" | "ForegroundStaging") {
        return true;
    }
    class_name == "XamlExplorerHostIslandWindow"
        && title.trim().eq_ignore_ascii_case("Task Switching")
}

/// Returns `true` if a system notification should remain visible given persistent
/// per-ID dismissals and the last "Clear all" cutoff timestamp (100ns FILETIME).
pub fn should_keep_notification(
    notif_id: i64,
    arrival_100ns: i64,
    dismissed_ids: &std::collections::HashSet<i64>,
    cleared_before_100ns: i64,
) -> bool {
    if dismissed_ids.contains(&notif_id) {
        return false;
    }
    if arrival_100ns > 0 && arrival_100ns <= cleared_before_100ns {
        return false;
    }
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskbarItem {
    pub key: String,
    pub name: String,
    pub pinned: Option<PinnedApp>,
    pub windows: Vec<WindowEntry>,
    pub is_active: bool,
    pub is_flashing: bool,
}

impl TaskbarItem {
    pub fn icon_source(&self) -> Option<&str> {
        if let Some(pin) = &self.pinned {
            if !pin.icon_path.is_empty() {
                return Some(pin.icon_path.as_str());
            }
            if !pin.target.is_empty() {
                return Some(pin.target.as_str());
            }
        }
        if let Some(icon) = self
            .windows
            .first()
            .and_then(|w| w.relaunch_icon.as_deref())
            .filter(|s| !s.is_empty())
        {
            return Some(icon);
        }
        self.windows
            .first()
            .map(|w| w.exe_path.as_str())
            .filter(|s| !s.is_empty())
    }

    pub fn icon_aumid(&self) -> Option<&str> {
        if let Some(aumid) = self
            .windows
            .iter()
            .find(|w| w.is_active)
            .and_then(|w| w.aumid.as_deref())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.windows
                    .iter()
                    .find_map(|w| w.aumid.as_deref().filter(|s| !s.is_empty()))
            })
        {
            return Some(aumid);
        }
        if let Some(pin) = &self.pinned {
            let target = pin.target.trim();
            if target.len() > "shell:AppsFolder\\".len()
                && target[.."shell:AppsFolder\\".len()].eq_ignore_ascii_case("shell:AppsFolder\\")
            {
                let rest = &target["shell:AppsFolder\\".len()..];
                if !rest.is_empty() {
                    return Some(rest);
                }
            }
            if pin.id.contains('!') {
                return Some(pin.id.as_str());
            }
        }
        None
    }

    pub fn primary_hwnd(&self) -> Option<isize> {
        self.windows
            .iter()
            .find(|w| w.is_active)
            .or_else(|| self.windows.first())
            .map(|w| w.hwnd)
    }
}

/// Parses a Windows icon resource specification like `"shell32.dll,-16739"` or
/// `"\"C:\\Windows\\System32\\imageres.dll\",-109"` into `(path, index)`.
pub fn parse_icon_resource_index(s: &str) -> Option<(&str, i32)> {
    let trimmed = s.trim();
    let (raw_path, raw_idx) = trimmed.rsplit_once(',')?;
    let idx: i32 = raw_idx.trim().parse().ok()?;
    let path = raw_path.trim().trim_matches('"');
    if path.is_empty() {
        return None;
    }
    let low = path.to_ascii_lowercase();
    let is_icon_host = low.ends_with(".exe")
        || low.ends_with(".dll")
        || low.ends_with(".ico")
        || low.ends_with(".cpl")
        || low.ends_with(".mun");
    if is_icon_host {
        Some((path, idx))
    } else {
        None
    }
}

/// Merges pinned shortcuts with currently running top-level windows.
/// Pinned items keep their user-defined order and absorb matching open windows; unpinned running
/// apps are grouped by `app_key` and appended in order of first appearance.
pub fn merge_pins_and_windows(pins: &[PinnedApp], windows: &[WindowEntry]) -> Vec<TaskbarItem> {
    let mut grouped: HashMap<String, Vec<WindowEntry>> = HashMap::new();
    let mut extra_order: Vec<String> = Vec::new();

    for w in windows {
        let key = if w.app_key.is_empty() {
            format!("hwnd:{}", w.hwnd)
        } else {
            w.app_key.clone()
        };
        if !grouped.contains_key(&key) {
            extra_order.push(key.clone());
        }
        grouped.entry(key).or_default().push(w.clone());
    }

    let mut out = Vec::with_capacity(pins.len() + extra_order.len());
    let mut consumed = std::collections::HashSet::new();

    for pin in pins {
        let wins = grouped.remove(&pin.id).unwrap_or_default();
        consumed.insert(pin.id.clone());
        let is_active = wins.iter().any(|w| w.is_active);
        let is_flashing = wins.iter().any(|w| w.is_flashing);
        out.push(TaskbarItem {
            key: pin.id.clone(),
            name: pin.name.clone(),
            pinned: Some(pin.clone()),
            windows: wins,
            is_active,
            is_flashing,
        });
    }

    for key in extra_order {
        if consumed.contains(&key) {
            continue;
        }
        if let Some(wins) = grouped.remove(&key) {
            let is_active = wins.iter().any(|w| w.is_active);
            let is_flashing = wins.iter().any(|w| w.is_flashing);
            let name = wins
                .first()
                .map(|w| {
                    if let Some(dn) = w.display_name.as_deref().map(str::trim).filter(|s| !s.is_empty())
                    {
                        return dn.to_string();
                    }
                    if key.contains("_crx_") || w.relaunch_cmd.is_some() {
                        let cleaned = clean_web_app_title(&w.title);
                        if !cleaned.is_empty() {
                            return cleaned;
                        }
                    }
                    let fallback = if !w.title.is_empty() {
                        w.title.as_str()
                    } else {
                        key.as_str()
                    };
                    friendly_app_name(&w.exe_path, fallback)
                })
                .unwrap_or_else(|| key.clone());
            out.push(TaskbarItem {
                key,
                name,
                pinned: None,
                windows: wins,
                is_active,
                is_flashing,
            });
        }
    }

    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiStatus {
    pub available: bool,
    pub radio_on: bool,
    pub connected: bool,
    pub ssid: String,
    pub signal_quality: u8,
}

impl Default for WifiStatus {
    fn default() -> Self {
        Self {
            available: false,
            radio_on: false,
            connected: false,
            ssid: String::new(),
            signal_quality: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioStatus {
    pub available: bool,
    pub volume_pct: u8,
    pub muted: bool,
    pub device_name: String,
}

impl Default for AudioStatus {
    fn default() -> Self {
        Self {
            available: false,
            volume_pct: 50,
            muted: false,
            device_name: "Speakers".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatteryStatus {
    pub present: bool,
    pub on_ac: bool,
    pub charging: bool,
    pub percent: u8,
    pub battery_saver: bool,
    pub remaining_secs: Option<u32>,
}

impl Default for BatteryStatus {
    fn default() -> Self {
        Self {
            present: false,
            on_ac: true,
            charging: false,
            percent: 100,
            battery_saver: false,
            remaining_secs: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyboardLayoutInfo {
    pub hkl: isize,
    pub lang_short: String,
    pub region_short: String,
    pub display_name: String,
}

impl Default for KeyboardLayoutInfo {
    fn default() -> Self {
        Self {
            hkl: 0,
            lang_short: "ENG".to_string(),
            region_short: "US".to_string(),
            display_name: "English (United States)".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerMode {
    PowerSaver,
    Balanced,
    HighPerformance,
}

impl PowerMode {
    pub fn label(self) -> &'static str {
        match self {
            PowerMode::PowerSaver => "Power Saver",
            PowerMode::Balanced => "Balanced",
            PowerMode::HighPerformance => "Best Perf",
        }
    }

    pub fn next(self) -> Self {
        match self {
            PowerMode::PowerSaver => PowerMode::Balanced,
            PowerMode::Balanced => PowerMode::HighPerformance,
            PowerMode::HighPerformance => PowerMode::PowerSaver,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrayEntrySource {
    Server,
    Uia,
    #[default]
    Registry,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrayAppEntry {
    pub key: String,
    pub name: String,
    pub exe_path: String,
    pub is_promoted: bool,
    pub running_pid: Option<u32>,
    pub uid: u32,
    pub owner_hwnd: isize,
    pub callback_msg: u32,
    pub version: u32,
    pub uia_runtime_id: Option<Vec<i32>>,
    pub tooltip: String,
    pub icon_revision: u64,
    pub source: TrayEntrySource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationSource {
    WinRt,
    TrayBalloon,
    FocusTimer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationEntry {
    pub id: u64,
    pub winrt_id: Option<u32>,
    pub app_name: String,
    pub title: String,
    pub body: String,
    pub time_label: String,
    pub source: NotificationSource,
}

/// Strips trailing Chromium browser suffixes from web app window titles.
pub fn clean_web_app_title(title: &str) -> String {
    let trimmed = title.trim();
    for suffix in [
        " - Google Chrome",
        " - Microsoft Edge",
        " - Brave",
        " - Chromium",
    ] {
        if let Some(base) = trimmed.strip_suffix(suffix) {
            return base.trim().to_string();
        }
    }
    trimmed.to_string()
}

fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let ent = &after[..semi];
            let decoded: Option<char> = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                    u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
                }
                _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn extract_cdata_and_strip_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while !rest.is_empty() {
        if let Some(cdata_start) = rest.find("<![CDATA[") {
            let before = &rest[..cdata_start];
            let mut in_tag = false;
            for ch in before.chars() {
                match ch {
                    '<' => in_tag = true,
                    '>' => in_tag = false,
                    _ if !in_tag => out.push(ch),
                    _ => {}
                }
            }
            let after_start = &rest[cdata_start + 9..];
            if let Some(cdata_end) = after_start.find("]]>") {
                out.push_str(&after_start[..cdata_end]);
                rest = &after_start[cdata_end + 3..];
            } else {
                out.push_str(after_start);
                break;
            }
        } else {
            let mut buf = String::with_capacity(rest.len());
            let mut in_tag = false;
            for ch in rest.chars() {
                match ch {
                    '<' => in_tag = true,
                    '>' => in_tag = false,
                    _ if !in_tag => buf.push(ch),
                    _ => {}
                }
            }
            out.push_str(&decode_xml_entities(&buf));
            break;
        }
    }
    out
}

/// Extracts inner text of `<text ...>...</text>` elements from Windows toast XML payloads in
/// document order, skipping attribution lines, decoding XML entities, and unwrapping CDATA.
pub fn parse_toast_xml_texts(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let bytes = xml.as_bytes();
    while pos < bytes.len() {
        let Some(rel_open) = xml[pos..].find("<text") else {
            break;
        };
        let open_start = pos + rel_open;
        let after_name = open_start + 5;
        if after_name >= bytes.len() {
            break;
        }
        let next_b = bytes[after_name];
        if !matches!(next_b, b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n') {
            pos = after_name;
            continue;
        }
        let Some(rel_gt) = xml[after_name..].find('>') else {
            break;
        };
        let gt_pos = after_name + rel_gt;
        let attrs = &xml[after_name..gt_pos];
        if attrs.trim_end().ends_with('/') {
            pos = gt_pos + 1;
            continue;
        }
        let content_start = gt_pos + 1;
        let Some(rel_close) = xml[content_start..].find("</text>") else {
            break;
        };
        let content_end = content_start + rel_close;
        pos = content_end + 7;

        let attrs_low = attrs.to_ascii_lowercase();
        if attrs_low.contains("placement=\"attribution\"")
            || attrs_low.contains("placement='attribution'")
        {
            continue;
        }

        let inner = &xml[content_start..content_end];
        let text = if inner.contains("<![CDATA[") {
            let mut combined = String::with_capacity(inner.len());
            let mut r = inner;
            while !r.is_empty() {
                if let Some(cs) = r.find("<![CDATA[") {
                    combined.push_str(&extract_cdata_and_strip_tags(&r[..cs]));
                    let a = &r[cs + 9..];
                    if let Some(ce) = a.find("]]>") {
                        combined.push_str(&a[..ce]);
                        r = &a[ce + 3..];
                    } else {
                        combined.push_str(a);
                        break;
                    }
                } else {
                    combined.push_str(&extract_cdata_and_strip_tags(r));
                    break;
                }
            }
            combined
        } else {
            extract_cdata_and_strip_tags(inner)
        };
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn strip_trailing_publisher_hash(s: &str) -> &str {
    if let Some(us) = s.rfind('_') {
        let suffix = &s[us + 1..];
        if (10..=14).contains(&suffix.len())
            && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return &s[..us];
        }
    }
    s
}

fn split_camel_and_separators(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len() + 8);
    let chars: Vec<char> = segment.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if matches!(ch, '_' | '-') {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            continue;
        }
        if i > 0 && ch.is_ascii_uppercase() {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
            if (prev.is_ascii_lowercase() || prev.is_ascii_digit() || (prev.is_ascii_uppercase() && next_lower))
                && !out.is_empty()
                && !out.ends_with(' ')
            {
                out.push(' ');
            }
        }
        out.push(ch);
    }
    out.trim().to_string()
}

/// Resolves a readable app name for a notification entry from an optional handler `DisplayName`
/// asset and the `NotificationHandler.PrimaryId` string.
pub fn friendly_notification_app_name(display_name: Option<&str>, primary_id: &str) -> String {
    if let Some(s) = display_name.map(str::trim) {
        if !s.is_empty() && !s.starts_with('@') && !s.starts_with("ms-resource:") {
            return s.to_string();
        }
    }
    let trimmed = primary_id.trim();
    if trimmed.is_empty() {
        return "Notification".to_string();
    }
    let no_bang = trimmed.split('!').next().unwrap_or(trimmed).trim();
    let cleaned = strip_trailing_publisher_hash(no_bang).trim();
    if cleaned.is_empty() {
        return "Notification".to_string();
    }
    if cleaned.contains('\\') || cleaned.contains('/') {
        let name = friendly_app_name(cleaned, "Notification");
        return if name.trim().is_empty() {
            "Notification".to_string()
        } else {
            name
        };
    }

    let low = cleaned.to_ascii_lowercase();
    let known = if low.contains("screensketch") {
        Some("Snipping Tool")
    } else if low.contains("sechealthui") || low.contains("securityandmaintenance") {
        Some("Windows Security")
    } else if low.contains("discord") {
        Some("Discord")
    } else if low.contains("whatsapp") {
        Some("WhatsApp")
    } else if low.contains("telegram") {
        Some("Telegram")
    } else if low.contains("spotify") {
        Some("Spotify")
    } else if low.contains("slack") {
        Some("Slack")
    } else if low.contains("teams") {
        Some("Microsoft Teams")
    } else if low.contains("outlook") {
        Some("Outlook")
    } else if low.contains("chrome") {
        Some("Google Chrome")
    } else if low.contains("msedge") {
        Some("Microsoft Edge")
    } else if low.contains("firefox") {
        Some("Firefox")
    } else if low.contains("brave") {
        Some("Brave")
    } else if low.contains("steam") {
        Some("Steam")
    } else if low.contains("vscode") || low.contains("visualstudiocode") {
        Some("Visual Studio Code")
    } else {
        None
    };
    if let Some(name) = known {
        return name.to_string();
    }

    let seg = cleaned
        .split('.')
        .rev()
        .map(str::trim)
        .find(|p| !p.is_empty())
        .unwrap_or(cleaned);
    let formatted = split_camel_and_separators(seg);
    if formatted.is_empty() {
        if low.contains("windows.shell.bluelight") || low.contains("systemtoast") {
            "Windows".to_string()
        } else {
            "Notification".to_string()
        }
    } else if low.contains("systemtoast") {
        "Windows".to_string()
    } else {
        formatted
    }
}

/// Maps an executable path (or filename) to a clean human-readable app name, falling back to
/// `fallback_title` when `exe_path` is empty.
pub fn friendly_app_name(exe_path: &str, fallback_title: &str) -> String {
    let trimmed = exe_path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return fallback_title.to_string();
    }
    let file_part = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    let stem = if file_part.len() > 4
        && file_part[file_part.len() - 4..].eq_ignore_ascii_case(".exe")
    {
        &file_part[..file_part.len() - 4]
    } else {
        file_part
    };
    let stem = stem.trim();
    if stem.is_empty() {
        return fallback_title.to_string();
    }
    let mapped = match stem.to_ascii_lowercase().as_str() {
        "chrome" => Some("Google Chrome"),
        "msedge" => Some("Microsoft Edge"),
        "firefox" => Some("Firefox"),
        "code" => Some("Visual Studio Code"),
        "wt" | "windowsterminal" => Some("Terminal"),
        "rust-explorer" => Some("Rust Explorer"),
        "win-lite-settings" => Some("Win-Lite Settings"),
        "quicksearch" => Some("QuickSearch"),
        "notepad" => Some("Notepad"),
        "discord" => Some("Discord"),
        "spotify" => Some("Spotify"),
        "slack" => Some("Slack"),
        "steam" => Some("Steam"),
        "taskmgr" => Some("Task Manager"),
        "calc" | "calculatorapp" => Some("Calculator"),
        "mspaint" => Some("Paint"),
        "cmd" => Some("Command Prompt"),
        "powershell" | "pwsh" => Some("PowerShell"),
        _ => None,
    };
    if let Some(name) = mapped {
        return name.to_string();
    }

    let words: Vec<String> = stem
        .split(['-', '_', ' '])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect();
    if words.is_empty() {
        fallback_title.to_string()
    } else {
        words.join(" ")
    }
}

/// Splits tray entries into `(promoted_bar_icons, overflow_icons)`, honoring user overrides and
/// the `max_promoted` cap. Excess promoted entries spill into overflow.
pub fn partition_tray_entries(
    entries: &[TrayAppEntry],
    prefs: &crate::config::TrayPrefs,
    max_promoted: usize,
    show_promoted: bool,
) -> (Vec<TrayAppEntry>, Vec<TrayAppEntry>) {
    let mut promoted = Vec::new();
    let mut overflow = Vec::new();
    for entry in entries {
        let wants_promoted = prefs
            .is_promoted_override(&entry.key)
            .unwrap_or(entry.is_promoted);
        if show_promoted && wants_promoted && promoted.len() < max_promoted {
            promoted.push(entry.clone());
        } else {
            overflow.push(entry.clone());
        }
    }
    (promoted, overflow)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiNetworkEntry {
    pub ssid: String,
    pub signal_quality: u8,
    pub secured: bool,
    pub connected: bool,
    pub in_range: bool,
    pub has_profile: bool,
}

/// Filters Wi-Fi networks for the Quick Settings Wi-Fi subpage tabs.
///
/// - `Available` tab (`saved_tab == false`): live in-range networks only; when Location
///   Privacy blocks scanning, shows only the currently connected network.
/// - `Saved` tab (`saved_tab == true`): saved networks that are currently in range when
///   scanning is allowed, or all saved profiles when Location Privacy blocks scanning.
pub fn filter_wifi_networks_for_tab(
    all: &[WifiNetworkEntry],
    saved_tab: bool,
    location_blocked: bool,
) -> Vec<WifiNetworkEntry> {
    all.iter()
        .filter(|n| {
            if saved_tab {
                if location_blocked {
                    n.has_profile
                } else {
                    n.has_profile && n.in_range
                }
            } else if location_blocked {
                n.connected
            } else {
                n.in_range
            }
        })
        .cloned()
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BluetoothDeviceCategory {
    Audio,
    Phone,
    Input,
    Computer,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BluetoothDeviceEntry {
    pub address: u64,
    pub name: String,
    pub connected: bool,
    pub category: BluetoothDeviceCategory,
    pub battery_pct: Option<u8>,
    pub audio_capable: bool,
}

pub fn signal_bars_to_pct(bars: u8) -> u8 {
    match bars {
        0 => 0,
        1 => 20,
        2 => 40,
        3 => 60,
        4 => 80,
        _ => 100,
    }
}

pub fn bt_category_from_cod(cod: u32) -> BluetoothDeviceCategory {
    match (cod >> 8) & 0x1F {
        0x04 => BluetoothDeviceCategory::Audio,
        0x02 => BluetoothDeviceCategory::Phone,
        0x05 => BluetoothDeviceCategory::Input,
        0x01 => BluetoothDeviceCategory::Computer,
        _ => BluetoothDeviceCategory::Other,
    }
}

pub fn bt_device_glyph(cat: BluetoothDeviceCategory) -> &'static str {
    match cat {
        BluetoothDeviceCategory::Audio => "\u{E7F6}",
        BluetoothDeviceCategory::Phone => "\u{E8EA}",
        BluetoothDeviceCategory::Input => "\u{E962}",
        BluetoothDeviceCategory::Computer => "\u{E7F8}",
        BluetoothDeviceCategory::Other => "\u{E702}",
    }
}

/// Extracts a 12-hex-digit Bluetooth MAC address from a Windows PnP instance ID.
pub fn parse_bt_mac_from_instance_id(instance_id: &str) -> Option<u64> {
    let last_seg = instance_id.rsplit('\\').next()?;
    for tok in last_seg.split(['&', '_']) {
        if tok.len() == 12 && tok.bytes().all(|b| b.is_ascii_hexdigit()) {
            return u64::from_str_radix(tok, 16).ok();
        }
    }
    let upper = instance_id.to_ascii_uppercase();
    for marker in ["BLUETOOTHDEVICE_", "DEV_"] {
        if let Some(pos) = upper.find(marker) {
            let rest = &upper[pos + marker.len()..];
            let cand: String = rest
                .bytes()
                .take_while(|b| b.is_ascii_hexdigit())
                .map(|b| b as char)
                .collect();
            if cand.len() == 12 {
                return u64::from_str_radix(&cand, 16).ok();
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppAudioSession {
    pub pid: u32,
    pub name: String,
    pub volume_pct: u8,
    pub muted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayTopology {
    Internal,
    Clone,
    Extend,
    External,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaStatus {
    pub active: bool,
    pub is_playing: bool,
    pub title: String,
    pub artist: String,
    pub source_app: String,
    pub source_aumid: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LofiStation {
    pub id: &'static str,
    pub name: &'static str,
    pub subtitle: &'static str,
    pub url: &'static str,
    pub fallback_urls: &'static [&'static str],
}

impl LofiStation {
    pub fn url_count(&self) -> usize {
        1 + self.fallback_urls.len()
    }

    pub fn stream_url(&self, mirror_idx: usize) -> &'static str {
        let count = self.url_count();
        let slot = mirror_idx % count;
        if slot == 0 {
            self.url
        } else {
            self.fallback_urls[slot - 1]
        }
    }
}

pub const LOFI_STATIONS: &[LofiStation] = &[
    LofiStation {
        id: "lofi_beats",
        name: "Lofi Beats",
        subtitle: "Chill hip-hop & study beats",
        url: "https://play.streamafrica.net/lofiradio",
        fallback_urls: &["https://ice1.somafm.com/fluid-128-mp3"],
    },
    LofiStation {
        id: "chillhop",
        name: "Chillhop",
        subtitle: "Jazzhop & mellow grooves",
        url: "https://fluxfm.streamabc.net/flx-chillhop-mp3-128-8581707",
        fallback_urls: &["https://streams.fluxfm.de/Chillhop/mp3-128/streams.fluxfm.de/"],
    },
    LofiStation {
        id: "groove_salad",
        name: "Groove Salad",
        subtitle: "Ambient downtempo · SomaFM",
        url: "https://ice1.somafm.com/groovesalad-128-mp3",
        fallback_urls: &[
            "https://ice2.somafm.com/groovesalad-128-mp3",
            "https://ice4.somafm.com/groovesalad-128-mp3",
            "https://ice6.somafm.com/groovesalad-128-mp3",
        ],
    },
    LofiStation {
        id: "vaporwaves",
        name: "Vaporwaves",
        subtitle: "Late-night synth & chillwave",
        url: "https://ice1.somafm.com/vaporwaves-128-mp3",
        fallback_urls: &[
            "https://ice2.somafm.com/vaporwaves-128-mp3",
            "https://ice4.somafm.com/vaporwaves-128-mp3",
        ],
    },
    LofiStation {
        id: "fluid",
        name: "Fluid",
        subtitle: "Instrumental hip-hop & liquid · SomaFM",
        url: "https://ice1.somafm.com/fluid-128-mp3",
        fallback_urls: &[
            "https://ice2.somafm.com/fluid-128-mp3",
            "https://ice4.somafm.com/fluid-128-mp3",
        ],
    },
    LofiStation {
        id: "nightride",
        name: "Nightride FM",
        subtitle: "Synthwave & outrun · Nightride",
        url: "https://stream.nightride.fm/nightride.mp3",
        fallback_urls: &["https://stream.nightride.fm/datawave.mp3"],
    },
    LofiStation {
        id: "chillsynth",
        name: "Chillsynth",
        subtitle: "Dreamy retro & focus · Nightride",
        url: "https://stream.nightride.fm/chillsynth.mp3",
        fallback_urls: &["https://stream.nightride.fm/nightride.mp3"],
    },
    LofiStation {
        id: "drone_zone",
        name: "Drone Zone",
        subtitle: "Deep focus space ambient · SomaFM",
        url: "https://ice1.somafm.com/dronezone-128-mp3",
        fallback_urls: &[
            "https://ice2.somafm.com/dronezone-128-mp3",
            "https://ice4.somafm.com/dronezone-128-mp3",
        ],
    },
    LofiStation {
        id: "swiss_jazz",
        name: "Radio Swiss Jazz",
        subtitle: "Smooth & classic jazz",
        url: "https://stream.srg-ssr.ch/m/rsj/mp3_128",
        fallback_urls: &["https://stream.srg-ssr.ch/m/rsc_de/mp3_128"],
    },
    LofiStation {
        id: "radio_paradise",
        name: "Radio Paradise",
        subtitle: "Mellow eclectic mix",
        url: "https://stream.radioparadise.com/mellow-192",
        fallback_urls: &["https://stream.radioparadise.com/mellow-128"],
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RadioStatus {
    pub active_station: Option<usize>,
    pub is_playing: bool,
    pub is_buffering: bool,
    pub is_reconnecting: bool,
    pub volume_pct: u8,
    pub error: String,
}

impl Default for RadioStatus {
    fn default() -> Self {
        Self {
            active_station: None,
            is_playing: false,
            is_buffering: false,
            is_reconnecting: false,
            volume_pct: 55,
            error: String::new(),
        }
    }
}

/// Resolves the active media display state, returning `(displayed_media, is_radio_source)`.
pub fn effective_media_status(smtc: &MediaStatus, radio: &RadioStatus) -> (MediaStatus, bool) {
    if let Some(idx) = radio.active_station {
        if let Some(st) = LOFI_STATIONS.get(idx) {
            if radio.is_playing || radio.is_buffering || radio.is_reconnecting || !smtc.active {
                let artist = if radio.is_reconnecting {
                    "Reconnecting...".to_string()
                } else if radio.is_buffering {
                    "Connecting...".to_string()
                } else {
                    st.subtitle.to_string()
                };
                return (
                    MediaStatus {
                        active: true,
                        is_playing: radio.is_playing || radio.is_buffering || radio.is_reconnecting,
                        title: st.name.to_string(),
                        artist,
                        source_app: "Lofi Radio".to_string(),
                        source_aumid: String::new(),
                    },
                    true,
                );
            }
        }
    }
    (smtc.clone(), false)
}

#[derive(Debug, Clone, Default)]
pub struct SystemStatusSnapshot {
    pub wifi: WifiStatus,
    pub bluetooth_on: bool,
    pub bluetooth_connected_name: String,
    pub bluetooth_connected_count: usize,
    pub airplane_mode: bool,
    pub night_light_on: bool,
    pub hotspot_on: bool,
    pub audio: AudioStatus,
    pub battery: BatteryStatus,
    pub brightness_pct: Option<u8>,
    pub power_mode: Option<PowerMode>,
    pub keyboard: KeyboardLayoutInfo,
    pub media: MediaStatus,
    pub radio: RadioStatus,
    pub memory_used_pct: u8,
    pub memory_used_gb: f32,
    pub memory_total_gb: f32,
}

/// Formats a compact hover tooltip for the active SMTC media session.
pub fn format_media_tooltip(media: &MediaStatus) -> String {
    let title = media.title.trim();
    let artist = media.artist.trim();
    let base = match (title.is_empty(), artist.is_empty()) {
        (false, false) => format!("{title} — {artist}"),
        (false, true) => title.to_string(),
        (true, false) => artist.to_string(),
        (true, true) => {
            let app = media.source_app.trim();
            if !app.is_empty() {
                app.to_string()
            } else {
                "Media".to_string()
            }
        }
    };
    if media.active && !media.is_playing {
        format!("{base} (Paused)")
    } else {
        base
    }
}

pub fn format_clock_time(
    hour24: u16,
    minute: u16,
    second: u16,
    use_24h: bool,
    show_seconds: bool,
) -> String {
    if use_24h {
        if show_seconds {
            format!("{hour24:02}:{minute:02}:{second:02}")
        } else {
            format!("{hour24:02}:{minute:02}")
        }
    } else {
        let suffix = if hour24 >= 12 { "PM" } else { "AM" };
        let h12 = match hour24 % 12 {
            0 => 12,
            h => h,
        };
        if show_seconds {
            format!("{h12}:{minute:02}:{second:02} {suffix}")
        } else {
            format!("{h12}:{minute:02} {suffix}")
        }
    }
}

pub fn format_short_date(year: u16, month: u16, day: u16) -> String {
    format!("{month}/{day}/{year}")
}

/// Returns a Segoe Fluent Icons glyph for Wi-Fi state.
pub fn wifi_glyph(wifi: &WifiStatus) -> &'static str {
    if !wifi.available || !wifi.connected {
        "\u{F384}" // Globe / disconnected
    } else if wifi.signal_quality >= 75 {
        "\u{E701}" // Full Wi-Fi bars
    } else if wifi.signal_quality >= 40 {
        "\u{E874}" // 3-bar Wi-Fi
    } else if wifi.signal_quality > 0 {
        "\u{E873}" // 2-bar Wi-Fi
    } else {
        "\u{E872}" // 1-bar Wi-Fi
    }
}

/// Returns a Segoe Fluent Icons glyph for audio volume/mute state.
pub fn volume_glyph(audio: &AudioStatus) -> &'static str {
    if audio.muted || audio.volume_pct == 0 {
        "\u{E74F}" // Mute
    } else if audio.volume_pct < 33 {
        "\u{E993}" // Volume 1
    } else if audio.volume_pct < 66 {
        "\u{E994}" // Volume 2
    } else {
        "\u{E767}" // Volume 3
    }
}

/// Returns a Segoe Fluent Icons glyph for battery charge/AC state.
pub fn battery_glyph(bat: &BatteryStatus) -> &'static str {
    if !bat.present {
        return "\u{EA16}"; // Power / AC desktop
    }
    if bat.charging {
        return match bat.percent {
            95..=100 => "\u{EA93}",
            70..=94 => "\u{EBBA}",
            40..=69 => "\u{EBB7}",
            15..=39 => "\u{EBB4}",
            _ => "\u{EBB2}",
        };
    }
    if bat.battery_saver {
        return "\u{EBC0}";
    }
    match bat.percent {
        95..=100 => "\u{EBA0}",
        80..=94 => "\u{EBAC}",
        60..=79 => "\u{EBAA}",
        40..=59 => "\u{EBA8}",
        20..=39 => "\u{EBA5}",
        _ => "\u{EBA2}",
    }
}

pub fn battery_summary(bat: &BatteryStatus) -> String {
    if !bat.present {
        return "AC Power".to_string();
    }
    let state = if bat.charging {
        "Charging"
    } else if bat.on_ac {
        "Plugged in"
    } else if let Some(secs) = bat.remaining_secs {
        let mins = secs / 60;
        let h = mins / 60;
        let m = mins % 60;
        return format!("{}% ({}h {}m)", bat.percent, h, m);
    } else {
        "On battery"
    };
    format!("{}% · {}", bat.percent, state)
}

/// Returns `true` only for genuinely hidden background/minimized tray apps (excluding shell hosts,
/// promoted visible icons, and apps that already have a visible taskbar window).
pub fn should_show_in_hidden_tray(
    key: &str,
    is_promoted: bool,
    visible_app_keys: &std::collections::HashSet<String>,
) -> bool {
    let k = key.trim().to_ascii_lowercase();
    if k.is_empty() || is_promoted || visible_app_keys.contains(&k) {
        return false;
    }
    const SHELL_HOSTS: &[&str] = &[
        "explorer",
        "rust-explorer",
        "rust-taskbar",
        "shellexperiencehost",
        "startmenuexperiencehost",
        "searchhost",
        "textinputhost",
        "applicationframehost",
        "runtimebroker",
        "systemsettings",
        "sihost",
        "dwm",
        "ctfmon",
    ];
    !SHELL_HOSTS.contains(&k.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(id: &str, name: &str) -> PinnedApp {
        PinnedApp {
            id: id.into(),
            name: name.into(),
            target: format!("{id}.exe"),
            args: String::new(),
            icon_path: String::new(),
            aumid: None,
        }
    }

    fn win(hwnd: isize, key: &str, title: &str, active: bool) -> WindowEntry {
        WindowEntry {
            hwnd,
            pid: hwnd as u32 * 10,
            title: title.into(),
            exe_path: format!("C:\\Apps\\{key}.exe"),
            app_key: key.into(),
            aumid: None,
            display_name: None,
            relaunch_cmd: None,
            relaunch_icon: None,
            is_minimized: false,
            is_active: active,
            is_flashing: false,
            monitor_id: 1,
            desktop_id: None,
        }
    }

    #[test]
    fn merges_windows_into_pinned_slots_and_groups_unpinned() {
        let pins = vec![pin("chrome", "Chrome"), pin("code", "VS Code")];
        let windows = vec![
            win(1, "chrome", "Tab 1", false),
            win(2, "notepad", "Notes.txt", true),
            win(3, "chrome", "Tab 2", false),
            win(4, "notepad", "Todo.txt", false),
        ];

        let items = merge_pins_and_windows(&pins, &windows);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].key, "chrome");
        assert_eq!(items[0].windows.len(), 2);
        assert!(!items[0].is_active);
        assert_eq!(items[1].key, "code");
        assert!(items[1].windows.is_empty());
        assert_eq!(items[2].key, "notepad");
        assert_eq!(items[2].windows.len(), 2);
        assert!(items[2].is_active);
        assert_eq!(items[2].primary_hwnd(), Some(2));
    }

    #[test]
    fn formats_clock_and_date() {
        assert_eq!(format_clock_time(0, 5, 9, false, false), "12:05 AM");
        assert_eq!(format_clock_time(16, 11, 0, false, false), "4:11 PM");
        assert_eq!(format_clock_time(16, 11, 7, true, true), "16:11:07");
        assert_eq!(format_short_date(2026, 12, 17), "12/17/2026");
    }

    #[test]
    fn selects_expected_tray_glyphs() {
        let muted = AudioStatus {
            available: true,
            volume_pct: 60,
            muted: true,
            device_name: "Spk".into(),
        };
        assert_eq!(volume_glyph(&muted), "\u{E74F}");

        let loud = AudioStatus {
            muted: false,
            volume_pct: 80,
            ..muted
        };
        assert_eq!(volume_glyph(&loud), "\u{E767}");

        let bat = BatteryStatus {
            present: true,
            on_ac: false,
            charging: false,
            percent: 75,
            battery_saver: false,
            remaining_secs: Some(5400),
        };
        assert_eq!(battery_summary(&bat), "75% (1h 30m)");
    }

    #[test]
    fn cycles_power_modes_and_selects_wifi_battery_glyphs() {
        assert_eq!(PowerMode::PowerSaver.next(), PowerMode::Balanced);
        assert_eq!(PowerMode::Balanced.next(), PowerMode::HighPerformance);
        assert_eq!(PowerMode::HighPerformance.next(), PowerMode::PowerSaver);

        let wifi_off = WifiStatus::default();
        assert_eq!(wifi_glyph(&wifi_off), "\u{F384}");
        assert_ne!(wifi_glyph(&wifi_off), "\u{E704}");
        let wifi_strong = WifiStatus {
            available: true,
            radio_on: true,
            connected: true,
            ssid: "Home".into(),
            signal_quality: 90,
        };
        assert_eq!(wifi_glyph(&wifi_strong), "\u{E701}");
        let wifi_med = WifiStatus {
            signal_quality: 55,
            ..wifi_strong.clone()
        };
        assert_eq!(wifi_glyph(&wifi_med), "\u{E874}");

        let desktop_ac = BatteryStatus::default();
        assert_eq!(battery_glyph(&desktop_ac), "\u{EA16}");
        assert_eq!(battery_summary(&desktop_ac), "AC Power");
    }

    #[test]
    fn hidden_tray_filter_excludes_shell_promoted_and_visible_apps() {
        let visible: std::collections::HashSet<String> = ["sampleapp".to_string()]
            .into_iter()
            .collect();
        assert!(should_show_in_hidden_tray("sampleapphelper", false, &visible));
        assert!(should_show_in_hidden_tray("discord", false, &visible));
        assert!(!should_show_in_hidden_tray("sampleapp", false, &visible));
        assert!(!should_show_in_hidden_tray("discord", true, &visible));
        assert!(!should_show_in_hidden_tray("explorer", false, &visible));
        assert!(!should_show_in_hidden_tray("rust-explorer", false, &visible));
        assert!(!should_show_in_hidden_tray("rust-taskbar", false, &visible));
        assert!(!should_show_in_hidden_tray("", false, &visible));
    }

    #[test]
    fn friendly_app_name_maps_known_and_title_cases_unknown() {
        assert_eq!(
            friendly_app_name(r"C:\Program Files\Google\Chrome\chrome.exe", "Tab"),
            "Google Chrome"
        );
        assert_eq!(friendly_app_name(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", ""), "PowerShell");
        assert_eq!(friendly_app_name(r"C:\Tools\my-cool_app.exe", "Fallback"), "My Cool App");
        assert_eq!(friendly_app_name("", "Window Title"), "Window Title");
        assert_eq!(friendly_app_name("wt.exe", ""), "Terminal");
        assert_eq!(friendly_app_name("rust-explorer.exe", ""), "Rust Explorer");
    }

    #[test]
    fn merge_uses_friendly_app_name_for_unpinned_windows() {
        let windows = vec![win(10, "notepad", "Scratch.txt", true)];
        let items = merge_pins_and_windows(&[], &windows);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "Notepad");
    }

    #[test]
    fn partition_tray_entries_respects_overrides_flag_and_cap() {
        let mk = |key: &str, is_promoted: bool| TrayAppEntry {
            key: key.into(),
            name: key.into(),
            is_promoted,
            ..TrayAppEntry::default()
        };
        let entries = vec![
            mk("discord", true),
            mk("spotify", true),
            mk("steam", true),
            mk("slack", false),
        ];
        let mut prefs = crate::config::TrayPrefs::default();
        prefs.set_promoted("discord", false);
        prefs.set_promoted("slack", true);

        // Promoted order: spotify, steam, slack -> capped at 2 -> slack spills to overflow.
        let (promoted, overflow) = partition_tray_entries(&entries, &prefs, 2, true);
        let p_keys: Vec<_> = promoted.iter().map(|e| e.key.as_str()).collect();
        let o_keys: Vec<_> = overflow.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(p_keys, vec!["spotify", "steam"]);
        assert_eq!(o_keys, vec!["discord", "slack"]);

        // When show_promoted is false, all go to overflow.
        let (promoted2, overflow2) = partition_tray_entries(&entries, &prefs, 5, false);
        assert!(promoted2.is_empty());
        assert_eq!(overflow2.len(), 4);
    }

    #[test]
    fn unpinned_chrome_pwa_gets_separate_slot_title_and_icon() {
        let pins = vec![pin("chrome", "Google Chrome")];
        let mut pwa = win(
            42,
            "chrome._crx_abcdefghijklmnop",
            "Music Player - Google Chrome",
            true,
        );
        pwa.exe_path = r"C:\Program Files\Google\Chrome\Application\chrome.exe".into();
        pwa.aumid = Some("Chrome._crx_abcdefghijklmnop".into());
        pwa.relaunch_cmd = Some(
            r#""C:\Program Files\Google\Chrome\Application\chrome_proxy.exe" --app-id=abcdefghijklmnop"#
                .into(),
        );
        pwa.relaunch_icon = Some(r"C:\Apps\music.ico".into());

        let items = merge_pins_and_windows(&pins, &[pwa]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].key, "chrome");
        assert!(items[0].windows.is_empty());
        assert_eq!(items[1].key, "chrome._crx_abcdefghijklmnop");
        assert_eq!(items[1].name, "Music Player");
        assert_eq!(items[1].icon_source(), Some(r"C:\Apps\music.ico"));
    }

    #[test]
    fn format_media_tooltip_handles_title_artist_and_paused_state() {
        let mut m = MediaStatus {
            active: true,
            is_playing: true,
            title: "Midnight City".into(),
            artist: "M83".into(),
            source_app: "Chrome".into(),
            source_aumid: "Chrome._crx_abc".into(),
        };
        assert_eq!(format_media_tooltip(&m), "Midnight City — M83");
        m.is_playing = false;
        assert_eq!(format_media_tooltip(&m), "Midnight City — M83 (Paused)");
        m.artist.clear();
        assert_eq!(format_media_tooltip(&m), "Midnight City (Paused)");
        m.title.clear();
        m.is_playing = true;
        assert_eq!(format_media_tooltip(&m), "Chrome");
    }

    #[test]
    fn effective_media_status_prefers_playing_radio_and_validates_catalog() {
        assert!(LOFI_STATIONS.len() >= 10);
        let mut seen_ids = std::collections::HashSet::new();
        for st in LOFI_STATIONS {
            assert!(seen_ids.insert(st.id), "duplicate station id: {}", st.id);
            assert!(st.url.starts_with("https://"));
            assert!(!st.name.is_empty());
            assert!(!st.fallback_urls.is_empty());
            for fb in st.fallback_urls {
                assert!(fb.starts_with("https://"));
            }
            assert_eq!(st.stream_url(0), st.url);
            assert_eq!(st.stream_url(1), st.fallback_urls[0]);
            assert_eq!(st.stream_url(st.url_count()), st.url);
        }
        let smtc_idle = MediaStatus::default();
        let radio_idle = RadioStatus::default();
        let (eff0, is_r0) = effective_media_status(&smtc_idle, &radio_idle);
        assert!(!eff0.active && !is_r0);

        let radio_play = RadioStatus {
            active_station: Some(0),
            is_playing: true,
            is_buffering: false,
            is_reconnecting: false,
            volume_pct: 55,
            error: String::new(),
        };
        let smtc_play = MediaStatus {
            active: true,
            is_playing: true,
            title: "Other".into(),
            artist: "App".into(),
            source_app: "Chrome".into(),
            source_aumid: "Chrome".into(),
        };
        let (eff1, is_r1) = effective_media_status(&smtc_play, &radio_play);
        assert!(is_r1 && eff1.active && eff1.title == "Lofi Beats");

        let mut radio_recon = radio_play.clone();
        radio_recon.is_playing = false;
        radio_recon.is_reconnecting = true;
        let (eff_r, is_rr) = effective_media_status(&smtc_play, &radio_recon);
        assert!(is_rr && eff_r.is_playing && eff_r.artist == "Reconnecting...");

        let mut radio_paused = radio_play.clone();
        radio_paused.is_playing = false;
        let (eff2, is_r2) = effective_media_status(&smtc_play, &radio_paused);
        assert!(!is_r2 && eff2.title == "Other");
    }

    #[test]
    fn parses_toast_xml_texts_and_skips_attribution() {
        let xml = r#"<toast><visual><binding template="ToastGeneric"><text id="1">New Message</text><text>Hello &amp; welcome &lt;user&gt; &#x2764;</text><text placement="attribution">via App</text><text placement='attribution'>ignored</text><text><![CDATA[Line <b>raw</b> & ok]]></text></binding></visual></toast>"#;
        let texts = parse_toast_xml_texts(xml);
        assert_eq!(
            texts,
            vec![
                "New Message".to_string(),
                "Hello & welcome <user> \u{2764}".to_string(),
                "Line <b>raw</b> & ok".to_string(),
            ]
        );
        assert_eq!(parse_toast_xml_texts("<toast><visual/></toast>"), Vec::<String>::new());
        let single = r#"<toast><visual><binding template="ToastGeneric"><text/><text>  Done!  </text></binding></visual></toast>"#;
        assert_eq!(parse_toast_xml_texts(single), vec!["Done!".to_string()]);
    }

    #[test]
    fn formats_friendly_notification_app_names() {
        assert_eq!(
            friendly_notification_app_name(Some("Custom App"), "Vendor.Pkg_8wekyb3d8bbwe!App"),
            "Custom App"
        );
        assert_eq!(
            friendly_notification_app_name(Some("ms-resource:DisplayName"), "com.squirrel.Discord.Discord"),
            "Discord"
        );
        assert_eq!(
            friendly_notification_app_name(Some("@{pkg}"), "DolbyLaboratories.DolbyAccess_rz1tebttyb220!App"),
            "Dolby Access"
        );
        assert_eq!(
            friendly_notification_app_name(None, "Microsoft.ScreenSketch_8wekyb3d8bbwe!App"),
            "Snipping Tool"
        );
        assert_eq!(
            friendly_notification_app_name(None, "Windows.SystemToast.SecurityAndMaintenance"),
            "Windows Security"
        );
        assert_eq!(friendly_notification_app_name(None, ""), "Notification");
    }

    #[test]
    fn parses_virtual_desktop_ids_and_formats_guid() {
        let mut blob = Vec::new();
        let g1: [u8; 16] = [
            0xC9, 0x01, 0x49, 0x18, 0x97, 0xA6, 0x9D, 0x4C, 0x8E, 0xAE, 0x7B, 0xC7, 0xAB, 0x6F,
            0x76, 0xA2,
        ];
        let g2: [u8; 16] = [
            0xE9, 0xE2, 0xE4, 0x0F, 0xA9, 0x18, 0x5A, 0x45, 0xAA, 0x06, 0xD9, 0x52, 0xEE, 0xD7,
            0xC8, 0x50,
        ];
        blob.extend_from_slice(&g1);
        blob.extend_from_slice(&g2);
        blob.extend_from_slice(&[0xAA, 0xBB]); // trailing partial bytes ignored

        let parsed = parse_virtual_desktop_ids(&blob);
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            format_guid_braced(&parsed[0]),
            "{184901C9-A697-4C9D-8EAE-7BC7AB6F76A2}"
        );
        assert_eq!(
            format_guid_braced(&parsed[1]),
            "{0FE4E2E9-18A9-455A-AA06-D952EED7C850}"
        );
    }

    #[test]
    fn identifies_native_task_view_and_excludes_alt_tab() {
        assert!(is_native_task_view_window("MultitaskingViewFrame", ""));
        assert!(is_native_task_view_window("XamlExplorerHostIslandWindow", "Task View"));
        assert!(is_native_task_view_window("XamlExplorerHostIslandWindow", "  task view "));
        assert!(!is_native_task_view_window("XamlExplorerHostIslandWindow", "Task Switching"));
        assert!(!is_native_task_view_window("XamlExplorerHostIslandWindow", ""));
        assert!(!is_native_task_view_window("ApplicationFrameWindow", "Task View"));
    }

    #[test]
    fn identifies_native_alt_tab_and_excludes_task_view() {
        assert!(is_native_alt_tab_window("XamlExplorerHostIslandWindow", "Task Switching"));
        assert!(is_native_alt_tab_window("XamlExplorerHostIslandWindow", " task switching "));
        assert!(is_native_alt_tab_window("TaskSwitcherWnd", ""));
        assert!(is_native_alt_tab_window("ForegroundStaging", ""));
        assert!(!is_native_alt_tab_window("XamlExplorerHostIslandWindow", "Task View"));
        assert!(!is_native_alt_tab_window("MultitaskingViewFrame", ""));
    }

    #[test]
    fn filters_dismissed_and_cleared_notifications() {
        let mut dismissed = std::collections::HashSet::new();
        dismissed.insert(42);
        let cutoff = 1_000_000i64;

        assert!(!should_keep_notification(42, 2_000_000, &dismissed, cutoff));
        assert!(!should_keep_notification(99, 1_000_000, &dismissed, cutoff));
        assert!(!should_keep_notification(99, 999_999, &dismissed, cutoff));
        assert!(should_keep_notification(99, 1_000_001, &dismissed, cutoff));
        assert!(should_keep_notification(99, 0, &dismissed, cutoff));
        assert!(!should_keep_notification(42, 0, &dismissed, cutoff));
    }

    #[test]
    fn parses_icon_resource_index_strings() {
        assert_eq!(
            parse_icon_resource_index("shell32.dll,-16739"),
            Some(("shell32.dll", -16739))
        );
        assert_eq!(
            parse_icon_resource_index("\"C:\\Windows\\System32\\imageres.dll\",-109"),
            Some(("C:\\Windows\\System32\\imageres.dll", -109))
        );
        assert_eq!(
            parse_icon_resource_index("app.exe,0"),
            Some(("app.exe", 0))
        );
        assert_eq!(parse_icon_resource_index("C:\\Apps\\a,b\\app.exe"), None);
        assert_eq!(parse_icon_resource_index("plain.exe"), None);
        assert_eq!(parse_icon_resource_index(",0"), None);
        assert_eq!(parse_icon_resource_index("file.txt,0"), None);
    }

    #[test]
    fn converts_signal_bars_and_parses_bt_metadata() {
        assert_eq!(signal_bars_to_pct(0), 0);
        assert_eq!(signal_bars_to_pct(1), 20);
        assert_eq!(signal_bars_to_pct(2), 40);
        assert_eq!(signal_bars_to_pct(3), 60);
        assert_eq!(signal_bars_to_pct(4), 80);
        assert_eq!(signal_bars_to_pct(5), 100);
        assert_eq!(signal_bars_to_pct(6), 100);

        assert_eq!(bt_category_from_cod(0x240404), BluetoothDeviceCategory::Audio);
        assert_eq!(bt_category_from_cod(0x5A420C), BluetoothDeviceCategory::Phone);
        assert_eq!(bt_category_from_cod(0x002540), BluetoothDeviceCategory::Input);
        assert_eq!(bt_category_from_cod(0x00010C), BluetoothDeviceCategory::Computer);
        assert_eq!(bt_category_from_cod(0), BluetoothDeviceCategory::Other);

        assert_eq!(bt_device_glyph(BluetoothDeviceCategory::Audio), "\u{E7F6}");
        assert_eq!(bt_device_glyph(BluetoothDeviceCategory::Phone), "\u{E8EA}");
        assert_eq!(bt_device_glyph(BluetoothDeviceCategory::Input), "\u{E962}");
        assert_eq!(bt_device_glyph(BluetoothDeviceCategory::Computer), "\u{E7F8}");
        assert_eq!(bt_device_glyph(BluetoothDeviceCategory::Other), "\u{E702}");

        assert_eq!(
            parse_bt_mac_from_instance_id(
                r"BTHENUM\{0000111E-0000-1000-8000-00805F9B34FB}_VID&000105D6_PID&000A\7&168C4F3B&0&2D03DBF02ABD_C00000000"
            ),
            Some(0x2D03DBF02ABD)
        );
        assert_eq!(
            parse_bt_mac_from_instance_id(
                r"BTHENUM\DEV_2D03DBF02ABD\7&168C4F3B&0&BLUETOOTHDEVICE_2D03DBF02ABD"
            ),
            Some(0x2D03DBF02ABD)
        );
        assert_eq!(parse_bt_mac_from_instance_id(r"USB\VID_8087&PID_0036\5&16D8DA44&0&10"), None);
        assert_eq!(parse_bt_mac_from_instance_id("invalid"), None);
    }

    #[test]
    fn filters_wifi_networks_for_available_and_saved_tabs() {
        let all = vec![
            WifiNetworkEntry {
                ssid: "Home".into(),
                signal_quality: 80,
                secured: true,
                connected: true,
                in_range: true,
                has_profile: true,
            },
            WifiNetworkEntry {
                ssid: "Neighbor".into(),
                signal_quality: 55,
                secured: true,
                connected: false,
                in_range: true,
                has_profile: false,
            },
            WifiNetworkEntry {
                ssid: "Work".into(),
                signal_quality: 65,
                secured: true,
                connected: false,
                in_range: true,
                has_profile: true,
            },
            WifiNetworkEntry {
                ssid: "OldCafe".into(),
                signal_quality: 0,
                secured: true,
                connected: false,
                in_range: false,
                has_profile: true,
            },
        ];

        let avail_live: Vec<_> = filter_wifi_networks_for_tab(&all, false, false)
            .into_iter()
            .map(|n| n.ssid)
            .collect();
        assert_eq!(avail_live, vec!["Home", "Neighbor", "Work"]);

        let saved_live: Vec<_> = filter_wifi_networks_for_tab(&all, true, false)
            .into_iter()
            .map(|n| n.ssid)
            .collect();
        assert_eq!(saved_live, vec!["Home", "Work"]);

        let avail_blocked: Vec<_> = filter_wifi_networks_for_tab(&all, false, true)
            .into_iter()
            .map(|n| n.ssid)
            .collect();
        assert_eq!(avail_blocked, vec!["Home"]);

        let saved_blocked: Vec<_> = filter_wifi_networks_for_tab(&all, true, true)
            .into_iter()
            .map(|n| n.ssid)
            .collect();
        assert_eq!(saved_blocked, vec!["Home", "Work", "OldCafe"]);
    }
}
