use std::collections::HashSet;
use std::path::PathBuf;

pub use win_lite_core::d2d::IconPixels;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewMode {
    #[default]
    Details,
    ThumbnailGrid,
}

impl ViewMode {
    pub fn toggled(self) -> Self {
        match self {
            ViewMode::Details => ViewMode::ThumbnailGrid,
            ViewMode::ThumbnailGrid => ViewMode::Details,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ViewMode::Details => "details",
            ViewMode::ThumbnailGrid => "grid",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "grid" | "thumbnail_grid" => ViewMode::ThumbnailGrid,
            _ => ViewMode::Details,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    ThisPc,
    Dir(String),
}

impl Location {
    pub fn title(&self) -> String {
        match self {
            Location::ThisPc => "This PC".to_string(),
            Location::Dir(p) => folder_display_name(p),
        }
    }

    pub fn address_text(&self) -> String {
        match self {
            Location::ThisPc => "This PC".to_string(),
            Location::Dir(p) => p.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub name_lower: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_secs: i64,
    pub modified_str: String,
    pub type_label: String,
    pub extension: String,
    pub is_hidden: bool,
}

#[derive(Debug, Clone)]
pub struct DriveInfo {
    pub root: String,
    pub label: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortField {
    Name,
    Modified,
    Type,
    Size,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

impl SortOrder {
    pub fn flipped(self) -> Self {
        match self {
            SortOrder::Asc => SortOrder::Desc,
            SortOrder::Desc => SortOrder::Asc,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SortOrder::Asc => "asc",
            SortOrder::Desc => "desc",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "desc" => SortOrder::Desc,
            _ => SortOrder::Asc,
        }
    }
}

impl SortField {
    pub fn as_str(self) -> &'static str {
        match self {
            SortField::Name => "name",
            SortField::Modified => "modified",
            SortField::Type => "type",
            SortField::Size => "size",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "modified" => SortField::Modified,
            "type" => SortField::Type,
            "size" => SortField::Size,
            _ => SortField::Name,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GroupBy {
    #[default]
    None,
    Name,
    Modified,
    Type,
    Size,
}

impl GroupBy {
    pub fn as_str(self) -> &'static str {
        match self {
            GroupBy::None => "none",
            GroupBy::Name => "name",
            GroupBy::Modified => "modified",
            GroupBy::Type => "type",
            GroupBy::Size => "size",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "name" => GroupBy::Name,
            "modified" => GroupBy::Modified,
            "type" => GroupBy::Type,
            "size" => GroupBy::Size,
            _ => GroupBy::None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisplayRow {
    GroupHeader {
        key: String,
        label: String,
        count: usize,
        collapsed: bool,
    },
    Item {
        filtered_row: usize,
    },
}

#[derive(Debug, Clone)]
pub struct TabState {
    pub location: Location,
    pub back_stack: Vec<Location>,
    pub forward_stack: Vec<Location>,
    pub entries: Vec<FileEntry>,
    pub filtered_indices: Vec<usize>,
    pub display_rows: Vec<DisplayRow>,
    pub selected: HashSet<usize>,
    pub anchor_idx: Option<usize>,
    pub focused_idx: Option<usize>,
    pub scroll_y: i32,
    pub filter_text: String,
    pub sort_field: SortField,
    pub sort_order: SortOrder,
    pub group_by: GroupBy,
    pub collapsed_groups: HashSet<String>,
    pub view_mode: ViewMode,
    pub error_banner: Option<String>,
}

impl TabState {
    pub fn new(location: Location) -> Self {
        let (sort_field, sort_order, group_by) = crate::nav::default_view_for_location(&location);
        Self {
            location,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            entries: Vec::new(),
            filtered_indices: Vec::new(),
            display_rows: Vec::new(),
            selected: HashSet::new(),
            anchor_idx: None,
            focused_idx: None,
            scroll_y: 0,
            filter_text: String::new(),
            sort_field,
            sort_order,
            group_by,
            collapsed_groups: HashSet::new(),
            view_mode: ViewMode::Details,
            error_banner: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PaneState {
    pub tabs: Vec<TabState>,
    pub active_tab: usize,
    pub content_total_h: i32,
    pub content_view_h: i32,
}

impl PaneState {
    pub fn new(initial_tab: TabState) -> Self {
        Self {
            tabs: vec![initial_tab],
            active_tab: 0,
            content_total_h: 0,
            content_view_h: 0,
        }
    }

    pub fn tab(&self) -> &TabState {
        let idx = self.active_tab.min(self.tabs.len().saturating_sub(1));
        &self.tabs[idx]
    }

    pub fn tab_mut(&mut self) -> &mut TabState {
        let idx = self.active_tab.min(self.tabs.len().saturating_sub(1));
        self.active_tab = idx;
        &mut self.tabs[idx]
    }
}

#[derive(Debug, Clone)]
pub struct DualPaneState {
    pub enabled: bool,
    pub active_pane: usize,
    pub panes: [PaneState; 2],
}

impl DualPaneState {
    pub fn new(primary_tab: TabState) -> Self {
        let secondary_tab = TabState::new(Location::ThisPc);
        Self {
            enabled: false,
            active_pane: 0,
            panes: [PaneState::new(primary_tab), PaneState::new(secondary_tab)],
        }
    }

    pub fn active(&self) -> &PaneState {
        let idx = if self.enabled { self.active_pane.min(1) } else { 0 };
        &self.panes[idx]
    }

    pub fn active_mut(&mut self) -> &mut PaneState {
        let idx = if self.enabled { self.active_pane.min(1) } else { 0 };
        self.active_pane = idx;
        &mut self.panes[idx]
    }

    pub fn tab(&self) -> &TabState {
        self.active().tab()
    }

    pub fn tab_mut(&mut self) -> &mut TabState {
        self.active_mut().tab_mut()
    }

    pub fn toggle(&mut self) -> bool {
        self.enabled = !self.enabled;
        if self.enabled {
            if self.panes[1].tabs.is_empty() {
                self.panes[1].tabs.push(TabState::new(self.panes[0].tab().location.clone()));
                self.panes[1].active_tab = 0;
            }
        } else {
            self.active_pane = 0;
        }
        self.enabled
    }

    pub fn switch_active_pane(&mut self) -> usize {
        if self.enabled {
            self.active_pane = 1 - self.active_pane.min(1);
        } else {
            self.active_pane = 0;
        }
        self.active_pane
    }

    pub fn set_active_pane(&mut self, pane: usize) {
        if self.enabled && pane <= 1 {
            self.active_pane = pane;
        } else {
            self.active_pane = 0;
        }
    }

    pub fn inactive_pane_location(&self) -> Option<Location> {
        if !self.enabled {
            return None;
        }
        let other = 1 - self.active_pane.min(1);
        self.panes[other].tabs.get(self.panes[other].active_tab).map(|t| t.location.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTab {
    pub location: String,
    pub view_mode: ViewMode,
    pub sort_field: SortField,
    pub sort_order: SortOrder,
    pub group_by: Option<GroupBy>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPane {
    pub active_tab: usize,
    pub tabs: Vec<SessionTab>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionData {
    pub restore_on_launch: bool,
    pub dual_pane: bool,
    pub active_pane: usize,
    pub show_hidden: bool,
    pub panes: [SessionPane; 2],
}

impl SessionData {
    pub fn from_dual_pane(dp: &DualPaneState, show_hidden: bool, restore_on_launch: bool) -> Self {
        let to_pane = |p: &PaneState| SessionPane {
            active_tab: p.active_tab,
            tabs: p
                .tabs
                .iter()
                .map(|t| SessionTab {
                    location: t.location.address_text(),
                    view_mode: t.view_mode,
                    sort_field: t.sort_field,
                    sort_order: t.sort_order,
                    group_by: Some(t.group_by),
                })
                .collect(),
        };
        Self {
            restore_on_launch,
            dual_pane: dp.enabled,
            active_pane: dp.active_pane.min(1),
            show_hidden,
            panes: [to_pane(&dp.panes[0]), to_pane(&dp.panes[1])],
        }
    }

    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(512);
        out.push_str("{\n");
        out.push_str(&format!("  \"version\": 1,\n"));
        out.push_str(&format!("  \"restore_on_launch\": {},\n", self.restore_on_launch));
        out.push_str(&format!("  \"dual_pane\": {},\n", self.dual_pane));
        out.push_str(&format!("  \"active_pane\": {},\n", self.active_pane.min(1)));
        out.push_str(&format!("  \"show_hidden\": {},\n", self.show_hidden));
        out.push_str("  \"panes\": [\n");
        for (pi, pane) in self.panes.iter().enumerate() {
            out.push_str("    {\n");
            out.push_str(&format!("      \"active_tab\": {},\n", pane.active_tab));
            out.push_str("      \"tabs\": [\n");
            for (ti, tab) in pane.tabs.iter().enumerate() {
                out.push_str("        {");
                out.push_str(&format!("\"location\": \"{}\", ", json_escape(&tab.location)));
                out.push_str(&format!("\"view_mode\": \"{}\", ", tab.view_mode.as_str()));
                out.push_str(&format!("\"sort_field\": \"{}\", ", tab.sort_field.as_str()));
                out.push_str(&format!("\"sort_order\": \"{}\"", tab.sort_order.as_str()));
                if let Some(gb) = tab.group_by {
                    out.push_str(&format!(", \"group_by\": \"{}\"", gb.as_str()));
                }
                out.push('}');
                if ti + 1 < pane.tabs.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str("      ]\n");
            out.push_str("    }");
            if pi == 0 {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("  ]\n");
        out.push_str("}\n");
        out
    }

    pub fn from_json(src: &str) -> Option<Self> {
        let mut p = JsonParser::new(src);
        let root = p.parse_value()?.into_object()?;
        let restore_on_launch = root
            .iter()
            .find(|(k, _)| k == "restore_on_launch")
            .and_then(|(_, v)| v.as_bool())
            .unwrap_or(true);
        let dual_pane = root
            .iter()
            .find(|(k, _)| k == "dual_pane")
            .and_then(|(_, v)| v.as_bool())
            .unwrap_or(false);
        let active_pane = root
            .iter()
            .find(|(k, _)| k == "active_pane")
            .and_then(|(_, v)| v.as_usize())
            .unwrap_or(0)
            .min(1);
        let show_hidden = root
            .iter()
            .find(|(k, _)| k == "show_hidden")
            .and_then(|(_, v)| v.as_bool())
            .unwrap_or(false);

        let panes_arr = root
            .iter()
            .find(|(k, _)| k == "panes")
            .and_then(|(_, v)| v.as_array())?;

        let parse_pane = |val: Option<&JsonVal>| -> SessionPane {
            let Some(obj) = val.and_then(|v| v.as_object()) else {
                return SessionPane {
                    active_tab: 0,
                    tabs: vec![SessionTab {
                        location: "This PC".to_string(),
                        view_mode: ViewMode::Details,
                        sort_field: SortField::Name,
                        sort_order: SortOrder::Asc,
                        group_by: None,
                    }],
                };
            };
            let active_tab = obj
                .iter()
                .find(|(k, _)| k == "active_tab")
                .and_then(|(_, v)| v.as_usize())
                .unwrap_or(0);
            let mut tabs = Vec::new();
            if let Some(arr) = obj.iter().find(|(k, _)| k == "tabs").and_then(|(_, v)| v.as_array()) {
                for item in arr {
                    if let Some(tobj) = item.as_object() {
                        let loc = tobj
                            .iter()
                            .find(|(k, _)| k == "location")
                            .and_then(|(_, v)| v.as_str())
                            .unwrap_or("This PC")
                            .to_string();
                        let view_mode = tobj
                            .iter()
                            .find(|(k, _)| k == "view_mode")
                            .and_then(|(_, v)| v.as_str())
                            .map(ViewMode::parse)
                            .unwrap_or(ViewMode::Details);
                        let sort_field = tobj
                            .iter()
                            .find(|(k, _)| k == "sort_field")
                            .and_then(|(_, v)| v.as_str())
                            .map(SortField::parse)
                            .unwrap_or(SortField::Name);
                        let sort_order = tobj
                            .iter()
                            .find(|(k, _)| k == "sort_order")
                            .and_then(|(_, v)| v.as_str())
                            .map(SortOrder::parse)
                            .unwrap_or(SortOrder::Asc);
                        let group_by = tobj
                            .iter()
                            .find(|(k, _)| k == "group_by")
                            .and_then(|(_, v)| v.as_str())
                            .map(GroupBy::parse);
                        tabs.push(SessionTab {
                            location: loc,
                            view_mode,
                            sort_field,
                            sort_order,
                            group_by,
                        });
                    }
                }
            }
            if tabs.is_empty() {
                tabs.push(SessionTab {
                    location: "This PC".to_string(),
                    view_mode: ViewMode::Details,
                    sort_field: SortField::Name,
                    sort_order: SortOrder::Asc,
                    group_by: None,
                });
            }
            let clamped = active_tab.min(tabs.len().saturating_sub(1));
            SessionPane {
                active_tab: clamped,
                tabs,
            }
        };

        Some(Self {
            restore_on_launch,
            dual_pane,
            active_pane,
            show_hidden,
            panes: [parse_pane(panes_arr.first()), parse_pane(panes_arr.get(1))],
        })
    }
}

pub fn session_file_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|base| base.join("RustExplorer").join("session.json"))
}

pub fn save_session_to_path(path: &std::path::Path, session: &SessionData) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating session dir: {e}"))?;
    }
    let json = session.to_json();
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, &json).is_ok() {
        if std::fs::rename(&tmp, path).is_ok() {
            return Ok(());
        }
        let _ = std::fs::remove_file(&tmp);
    }
    std::fs::write(path, &json).map_err(|e| format!("Failed saving session: {e}"))
}

pub fn load_session_from_path(path: &std::path::Path) -> Option<SessionData> {
    let raw = std::fs::read_to_string(path).ok()?;
    SessionData::from_json(&raw)
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

enum JsonVal {
    Null,
    Bool(bool),
    Num(usize),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(Vec<(String, JsonVal)>),
}

impl JsonVal {
    fn into_object(self) -> Option<Vec<(String, JsonVal)>> {
        match self {
            JsonVal::Obj(v) => Some(v),
            _ => None,
        }
    }
    fn as_object(&self) -> Option<&[(String, JsonVal)]> {
        match self {
            JsonVal::Obj(v) => Some(v),
            _ => None,
        }
    }
    fn as_array(&self) -> Option<&[JsonVal]> {
        match self {
            JsonVal::Arr(v) => Some(v),
            _ => None,
        }
    }
    fn as_bool(&self) -> Option<bool> {
        match self {
            JsonVal::Bool(b) => Some(*b),
            _ => None,
        }
    }
    fn as_usize(&self) -> Option<usize> {
        match self {
            JsonVal::Num(n) => Some(*n),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            JsonVal::Str(s) => Some(s),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Option<JsonVal> {
        match self.peek()? {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(JsonVal::Str),
            b't' if self.bytes[self.pos..].starts_with(b"true") => {
                self.pos += 4;
                Some(JsonVal::Bool(true))
            }
            b'f' if self.bytes[self.pos..].starts_with(b"false") => {
                self.pos += 5;
                Some(JsonVal::Bool(false))
            }
            b'n' if self.bytes[self.pos..].starts_with(b"null") => {
                self.pos += 4;
                Some(JsonVal::Null)
            }
            c if c.is_ascii_digit() => self.parse_number(),
            _ => None,
        }
    }

    fn parse_number(&mut self) -> Option<JsonVal> {
        let start = self.pos;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
        s.parse::<usize>().ok().map(JsonVal::Num)
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Some(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self.bytes.get(self.pos)?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hex = std::str::from_utf8(self.bytes.get(self.pos..self.pos + 4)?).ok()?;
                        let code = u32::from_str_radix(hex, 16).ok()?;
                        self.pos += 4;
                        if let Some(ch) = char::from_u32(code) {
                            out.push(ch);
                        }
                    }
                    _ => return None,
                }
            } else {
                let rest = std::str::from_utf8(&self.bytes[self.pos..]).ok()?;
                let ch = rest.chars().next()?;
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        None
    }

    fn parse_array(&mut self) -> Option<JsonVal> {
        self.pos += 1; // '['
        let mut arr = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Some(JsonVal::Arr(arr));
        }
        loop {
            arr.push(self.parse_value()?);
            match self.peek()? {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    return Some(JsonVal::Arr(arr));
                }
                _ => return None,
            }
        }
    }

    fn parse_object(&mut self) -> Option<JsonVal> {
        self.pos += 1; // '{'
        let mut obj = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Some(JsonVal::Obj(obj));
        }
        loop {
            self.skip_ws();
            let k = self.parse_string()?;
            if self.peek()? != b':' {
                return None;
            }
            self.pos += 1;
            let v = self.parse_value()?;
            obj.push((k, v));
            match self.peek()? {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    return Some(JsonVal::Obj(obj));
                }
                _ => return None,
            }
        }
    }
}

pub fn folder_display_name(path: &str) -> String {
    let normalized = path.trim().replace('/', "\\");
    let trimmed = normalized.trim_end_matches('\\');
    if trimmed.eq_ignore_ascii_case("\\\\wsl.localhost") || trimmed.eq_ignore_ascii_case("\\\\wsl$") {
        return "Linux (WSL)".to_string();
    }
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        return format!("Local Disk ({})", trimmed);
    }
    trimmed
        .rsplit('\\')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
        .to_string()
}

/// Formats byte sizes in compact Windows Explorer style.
pub fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * 1024 * 1024;

    if bytes == 0 {
        return "0 KB".to_string();
    }
    if bytes < KB {
        return "1 KB".to_string();
    }
    if bytes < MB {
        return format!("{} KB", (bytes + KB - 1) / KB);
    }
    if bytes < GB {
        return format!("{:.1} MB", bytes as f64 / MB as f64);
    }
    format!("{:.2} GB", bytes as f64 / GB as f64)
}

/// Formats drive capacity (`"128.4 GB"`).
pub fn format_drive_gb(bytes: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.2} TB", b / TB)
    } else {
        format!("{:.1} GB", b / GB)
    }
}

/// Formats Unix epoch seconds (UTC) into `YYYY-MM-DD HH:MM` without pulling in `chrono`.
pub fn format_unix_timestamp(secs: i64) -> String {
    if secs <= 0 {
        return String::new();
    }
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

/// Maps common file extensions to friendly Windows Explorer type labels.
pub fn friendly_type_label(is_dir: bool, ext_lower: &str) -> String {
    if is_dir {
        return "File folder".to_string();
    }
    match ext_lower {
        "" => "File".to_string(),
        "exe" => "Application".to_string(),
        "msi" => "Windows Installer Package".to_string(),
        "dll" => "Application extension".to_string(),
        "lnk" => "Shortcut".to_string(),
        "url" => "Internet Shortcut".to_string(),
        "txt" | "log" => "Text Document".to_string(),
        "md" => "Markdown File".to_string(),
        "rs" => "Rust Source File".to_string(),
        "py" => "Python File".to_string(),
        "js" => "JavaScript File".to_string(),
        "ts" => "TypeScript File".to_string(),
        "json" => "JSON File".to_string(),
        "toml" => "TOML Config".to_string(),
        "yaml" | "yml" => "YAML File".to_string(),
        "ps1" => "Windows PowerShell Script".to_string(),
        "bat" | "cmd" => "Windows Batch File".to_string(),
        "sh" => "Shell Script".to_string(),
        "pdf" => "PDF Document".to_string(),
        "png" => "PNG Image".to_string(),
        "jpg" | "jpeg" => "JPEG Image".to_string(),
        "gif" => "GIF Image".to_string(),
        "webp" => "WebP Image".to_string(),
        "svg" => "SVG Image".to_string(),
        "mp4" => "MP4 Video".to_string(),
        "mkv" => "MKV Video".to_string(),
        "mp3" => "MP3 Audio".to_string(),
        "zip" => "Compressed (zipped) Folder".to_string(),
        "7z" => "7-Zip Archive".to_string(),
        "rar" => "RAR Archive".to_string(),
        "html" | "htm" => "HTML Document".to_string(),
        "css" => "Cascading Style Sheet".to_string(),
        "docx" => "Microsoft Word Document".to_string(),
        "xlsx" => "Microsoft Excel Worksheet".to_string(),
        "pptx" => "Microsoft PowerPoint Presentation".to_string(),
        other => format!("{} File", other.to_ascii_uppercase()),
    }
}

pub fn normalize_quick_access_path(path: &str) -> String {
    let norm = path.trim().replace('/', "\\");
    let trimmed = norm.trim_end_matches('\\');
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        format!("{trimmed}\\")
    } else if trimmed.is_empty() {
        norm
    } else {
        trimmed.to_string()
    }
}

pub fn is_quick_access_pinned(items: &[(String, String)], path: &str) -> bool {
    let target = normalize_quick_access_path(path);
    if target.is_empty() {
        return false;
    }
    items
        .iter()
        .any(|(_, p)| normalize_quick_access_path(p).eq_ignore_ascii_case(&target))
}

pub fn pin_quick_access(
    items: &mut Vec<(String, String)>,
    label: Option<&str>,
    path: &str,
) -> bool {
    let norm = normalize_quick_access_path(path);
    if norm.is_empty() || is_quick_access_pinned(items, &norm) {
        return false;
    }
    let name = label
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| folder_display_name(&norm));
    items.push((name, norm));
    true
}

pub fn unpin_quick_access(items: &mut Vec<(String, String)>, path: &str) -> bool {
    let target = normalize_quick_access_path(path);
    let before = items.len();
    items.retain(|(_, p)| !normalize_quick_access_path(p).eq_ignore_ascii_case(&target));
    items.len() != before
}

pub fn move_quick_access(items: &mut [(String, String)], idx: usize, delta: isize) -> bool {
    if idx >= items.len() || delta == 0 {
        return false;
    }
    let next = idx as isize + delta;
    if next < 0 || next >= items.len() as isize {
        return false;
    }
    items.swap(idx, next as usize);
    true
}

pub fn reorder_quick_access(
    items: &mut Vec<(String, String)>,
    from: usize,
    insert_before: usize,
) -> bool {
    if from >= items.len() {
        return false;
    }
    let slot = insert_before.min(items.len());
    if slot == from || slot == from + 1 {
        return false;
    }
    let item = items.remove(from);
    let target = if slot > from { slot - 1 } else { slot };
    items.insert(target, item);
    true
}

pub fn rename_quick_access(
    items: &mut [(String, String)],
    idx: usize,
    new_label: &str,
) -> bool {
    let trimmed = new_label.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Some((name, _)) = items.get_mut(idx) else {
        return false;
    };
    if name == trimmed {
        return false;
    }
    *name = trimmed.to_string();
    true
}

pub fn quick_access_file_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|base| base.join("RustExplorer").join("quick_access.json"))
}

pub fn quick_access_to_json(items: &[(String, String)]) -> String {
    let mut out = String::from("[\n");
    for (i, (name, path)) in items.iter().enumerate() {
        let comma = if i + 1 < items.len() { "," } else { "" };
        out.push_str(&format!(
            "  {{\"name\": \"{}\", \"path\": \"{}\"}}{comma}\n",
            json_escape(name),
            json_escape(path)
        ));
    }
    out.push_str("]\n");
    out
}

pub fn quick_access_from_json(raw: &str) -> Option<Vec<(String, String)>> {
    let mut parser = JsonParser::new(raw);
    let val = parser.parse_value()?;
    let arr = val.as_array()?;
    let mut items = Vec::with_capacity(arr.len());
    for el in arr {
        let obj = el.as_object()?;
        let path = obj
            .iter()
            .find(|(k, _)| k == "path")
            .and_then(|(_, v)| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let norm_path = normalize_quick_access_path(path);
        let name = obj
            .iter()
            .find(|(k, _)| k == "name")
            .and_then(|(_, v)| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| folder_display_name(&norm_path));
        if !is_quick_access_pinned(&items, &norm_path) {
            items.push((name, norm_path));
        }
    }
    Some(items)
}

pub fn save_quick_access_to_path(
    path: &std::path::Path,
    items: &[(String, String)],
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating quick access dir: {e}"))?;
    }
    let json = quick_access_to_json(items);
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, &json).is_ok() {
        if std::fs::rename(&tmp, path).is_ok() {
            return Ok(());
        }
        let _ = std::fs::remove_file(&tmp);
    }
    std::fs::write(path, &json).map_err(|e| format!("Failed saving quick access: {e}"))
}

pub fn load_quick_access_from_path(path: &std::path::Path) -> Option<Vec<(String, String)>> {
    let raw = std::fs::read_to_string(path).ok()?;
    quick_access_from_json(&raw)
}

pub fn load_quick_access() -> Option<Vec<(String, String)>> {
    quick_access_file_path().and_then(|p| load_quick_access_from_path(&p))
}

pub fn save_quick_access(items: &[(String, String)]) {
    if let Some(path) = quick_access_file_path() {
        let _ = save_quick_access_to_path(&path, items);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_access_json_roundtrips_including_empty() {
        let items = vec![
            ("Downloads".to_string(), "C:\\Users\\demo\\Downloads".to_string()),
            ("Projects".to_string(), "C:\\Projects".to_string()),
        ];
        let json = quick_access_to_json(&items);
        assert_eq!(quick_access_from_json(&json), Some(items.clone()));
        assert_eq!(quick_access_from_json("[]"), Some(Vec::new()));

        let path = std::env::temp_dir().join(format!(
            "rust_explorer_qa_test_{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        save_quick_access_to_path(&path, &items).expect("save succeeds");
        assert_eq!(load_quick_access_from_path(&path), Some(items));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn quick_access_mutations_dedup_move_rename_unpin() {
        let mut items = Vec::new();
        assert!(pin_quick_access(&mut items, None, "C:\\Projects\\"));
        assert!(!pin_quick_access(&mut items, Some("Duplicate"), "c:/projects"));
        assert!(pin_quick_access(&mut items, Some("Code"), "D:\\Code"));
        assert_eq!(items.len(), 2);
        assert_eq!(items[0], ("Projects".to_string(), "C:\\Projects".to_string()));
        assert!(is_quick_access_pinned(&items, "C:\\projects\\"));

        assert!(!move_quick_access(&mut items, 0, -1));
        assert!(move_quick_access(&mut items, 1, -1));
        assert_eq!(items[0].0, "Code");

        assert!(rename_quick_access(&mut items, 0, "  Work  "));
        assert_eq!(items[0].0, "Work");
        assert!(!rename_quick_access(&mut items, 0, "   "));

        assert!(unpin_quick_access(&mut items, "d:\\code\\"));
        assert_eq!(items.len(), 1);
        assert!(!unpin_quick_access(&mut items, "D:\\Code"));
    }

    #[test]
    fn quick_access_reorder_handles_forward_backward_and_noops() {
        let mk = |n: &str| (n.to_string(), format!("C:\\{n}"));
        let mut items = vec![mk("A"), mk("B"), mk("C"), mk("D")];

        // No-op moves: out of bounds, same slot (from), or immediately after (from + 1).
        assert!(!reorder_quick_access(&mut items, 4, 0));
        assert!(!reorder_quick_access(&mut items, 1, 1));
        assert!(!reorder_quick_access(&mut items, 1, 2));

        // Forward drag: A (0) before D (slot 3) -> [B, C, A, D].
        assert!(reorder_quick_access(&mut items, 0, 3));
        assert_eq!(
            items.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            vec!["B", "C", "A", "D"]
        );

        // Backward drag: A (2) before B (slot 0) -> [A, B, C, D].
        assert!(reorder_quick_access(&mut items, 2, 0));
        assert_eq!(
            items.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            vec!["A", "B", "C", "D"]
        );

        // Drag to end: A (0) to slot >= len -> [B, C, D, A].
        assert!(reorder_quick_access(&mut items, 0, 10));
        assert_eq!(
            items.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            vec!["B", "C", "D", "A"]
        );
    }
}
