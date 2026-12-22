use crate::model::{
    civil_from_days, DisplayRow, FileEntry, GroupBy, Location, SortField, SortOrder, TabState,
    ViewMode,
};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::atomic::{AtomicI64, Ordering as AtomicOrdering};
use std::time::{SystemTime, UNIX_EPOCH};

static LOCAL_UTC_OFFSET_SECS: AtomicI64 = AtomicI64::new(0);

pub fn set_local_utc_offset_secs(offset_secs: i64) {
    LOCAL_UTC_OFFSET_SECS.store(offset_secs, AtomicOrdering::Relaxed);
}

pub fn local_utc_offset_secs() -> i64 {
    LOCAL_UTC_OFFSET_SECS.load(AtomicOrdering::Relaxed)
}

pub fn is_wsl_root(path: &str) -> bool {
    let clean = strip_extended_length_prefix(path);
    let norm = clean.trim().replace('/', "\\");
    let trimmed = norm.trim_end_matches('\\');
    trimmed.eq_ignore_ascii_case("\\\\wsl.localhost") || trimmed.eq_ignore_ascii_case("\\\\wsl$")
}

pub fn wsl_root_prefix(path: &str) -> &'static str {
    let clean = strip_extended_length_prefix(path);
    let norm = clean.trim().replace('/', "\\");
    let trimmed = norm.trim_end_matches('\\');
    if trimmed.eq_ignore_ascii_case("\\\\wsl$") {
        "\\\\wsl$"
    } else {
        "\\\\wsl.localhost"
    }
}

pub fn is_downloads_location(loc: &Location) -> bool {
    let Location::Dir(path) = loc else {
        return false;
    };
    let norm = normalize_win_path(path);
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let user_dl = normalize_win_path(&format!("{}\\Downloads", profile.to_string_lossy()));
        if norm.eq_ignore_ascii_case(&user_dl) {
            return true;
        }
    }
    norm.to_ascii_lowercase().ends_with("\\downloads")
}

pub fn default_view_for_location(loc: &Location) -> (SortField, SortOrder, GroupBy) {
    if is_downloads_location(loc) {
        (SortField::Modified, SortOrder::Desc, GroupBy::Modified)
    } else {
        (SortField::Name, SortOrder::Asc, GroupBy::None)
    }
}

pub fn default_sort_for_location(loc: &Location) -> (SortField, SortOrder) {
    let (field, order, _) = default_view_for_location(loc);
    (field, order)
}

pub fn default_order_for_field(field: SortField) -> SortOrder {
    match field {
        SortField::Modified | SortField::Size => SortOrder::Desc,
        SortField::Name | SortField::Type => SortOrder::Asc,
    }
}

/// Windows `StrCmpLogicalW`-style natural string comparison.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0usize;
    let mut j = 0usize;

    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let mut ai_nz = i;
            while ai_nz < ab.len() && ab[ai_nz] == b'0' {
                ai_nz += 1;
            }
            let mut ai_end = ai_nz;
            while ai_end < ab.len() && ab[ai_end].is_ascii_digit() {
                ai_end += 1;
            }

            let mut bj_nz = j;
            while bj_nz < bb.len() && bb[bj_nz] == b'0' {
                bj_nz += 1;
            }
            let mut bj_end = bj_nz;
            while bj_end < bb.len() && bb[bj_end].is_ascii_digit() {
                bj_end += 1;
            }

            let alen = ai_end - ai_nz;
            let blen = bj_end - bj_nz;
            match alen.cmp(&blen) {
                Ordering::Equal => {}
                non_eq => return non_eq,
            }
            match ab[ai_nz..ai_end].cmp(&bb[bj_nz..bj_end]) {
                Ordering::Equal => {}
                non_eq => return non_eq,
            }
            let a_zeros = ai_nz - i;
            let b_zeros = bj_nz - j;
            match a_zeros.cmp(&b_zeros) {
                Ordering::Equal => {}
                non_eq => return non_eq,
            }
            i = ai_end;
            j = bj_end;
        } else {
            let ac = a[i..].chars().next().unwrap();
            let bc = b[j..].chars().next().unwrap();
            match ac.to_ascii_lowercase().cmp(&bc.to_ascii_lowercase()) {
                Ordering::Equal => {}
                non_eq => return non_eq,
            }
            i += ac.len_utf8();
            j += bc.len_utf8();
        }
    }

    ab.len().cmp(&bb.len()).then_with(|| a.cmp(b))
}

/// Maps Unix timestamps into Windows Explorer's `Date modified` grouping buckets:
/// `0=Today, 1=Yesterday, 2=Earlier this week, 3=Last week, 4=Earlier this month, 5=Last month, 6=Earlier this year, 7=A long time ago`.
pub fn date_group_bucket(modified_secs: i64, now_secs: i64) -> u8 {
    if modified_secs <= 0 {
        return 7;
    }
    let item_day = modified_secs.div_euclid(86_400);
    let now_day = now_secs.div_euclid(86_400);
    if item_day >= now_day {
        return 0;
    }
    if item_day == now_day - 1 {
        return 1;
    }
    // 1970-01-01 was Thursday (4); weekday 0=Sunday..6=Saturday.
    let now_weekday = (now_day + 4).rem_euclid(7);
    let start_of_this_week = now_day - now_weekday;
    if item_day >= start_of_this_week {
        return 2;
    }
    if item_day >= start_of_this_week - 7 {
        return 3;
    }
    let (ny, nm, _) = civil_from_days(now_day);
    let (iy, im, _) = civil_from_days(item_day);
    if iy == ny && im == nm {
        return 4;
    }
    let (prev_y, prev_m) = if nm == 1 { (ny - 1, 12) } else { (ny, nm - 1) };
    if iy == prev_y && im == prev_m {
        return 5;
    }
    if iy == ny {
        return 6;
    }
    7
}

pub fn date_group_label(bucket: u8) -> &'static str {
    match bucket {
        0 => "Today",
        1 => "Yesterday",
        2 => "Earlier this week",
        3 => "Last week",
        4 => "Earlier this month",
        5 => "Last month",
        6 => "Earlier this year",
        _ => "A long time ago",
    }
}

fn group_info_for_entry(
    entry: &FileEntry,
    group_by: GroupBy,
    now_local_secs: i64,
    tz_offset: i64,
) -> (u8, String, String) {
    match group_by {
        GroupBy::Modified => {
            let item_local = if entry.modified_secs > 0 {
                entry.modified_secs + tz_offset
            } else {
                0
            };
            let b = date_group_bucket(item_local, now_local_secs);
            (b, format!("mod:{b}"), date_group_label(b).to_string())
        }
        GroupBy::Name => {
            let ch = entry
                .name
                .chars()
                .next()
                .map(|c| c.to_ascii_uppercase())
                .unwrap_or('0');
            match ch {
                'A'..='H' => (1, "name:1".to_string(), "A–H".to_string()),
                'I'..='P' => (2, "name:2".to_string(), "I–P".to_string()),
                'Q'..='Z' => (3, "name:3".to_string(), "Q–Z".to_string()),
                _ => (0, "name:0".to_string(), "0–9".to_string()),
            }
        }
        GroupBy::Type => (
            0,
            format!("type:{}", entry.type_label.to_lowercase()),
            entry.type_label.clone(),
        ),
        GroupBy::Size => {
            if entry.is_dir {
                (0, "size:0".to_string(), "Unspecified".to_string())
            } else if entry.size == 0 {
                (1, "size:1".to_string(), "Empty (0 KB)".to_string())
            } else if entry.size <= 16_384 {
                (2, "size:2".to_string(), "Tiny (0 – 16 KB)".to_string())
            } else if entry.size <= 1_048_576 {
                (3, "size:3".to_string(), "Small (16 KB – 1 MB)".to_string())
            } else if entry.size <= 134_217_728 {
                (4, "size:4".to_string(), "Medium (1 – 128 MB)".to_string())
            } else if entry.size <= 1_073_741_824 {
                (5, "size:5".to_string(), "Large (128 MB – 1 GB)".to_string())
            } else {
                (6, "size:6".to_string(), "Huge (> 1 GB)".to_string())
            }
        }
        GroupBy::None => (0, String::new(), String::new()),
    }
}

/// Builds breadcrumb `(display_label, target_path)` pairs for an address bar path.
/// Returns `[("This PC", "__THIS_PC__"), ("Local Disk (C:)", "C:\\"), ...]`
pub fn breadcrumb_parts(loc: &Location) -> Vec<(String, String)> {
    let mut parts = vec![("This PC".to_string(), "__THIS_PC__".to_string())];
    let Location::Dir(path) = loc else {
        return parts;
    };

    let clean = strip_extended_length_prefix(path);
    let normalized = clean.replace('/', "\\");
    if normalized.starts_with("\\\\") {
        let trimmed = normalized.trim_start_matches('\\');
        let mut acc = "\\\\".to_string();
        for (i, seg) in trimmed.split('\\').filter(|s| !s.is_empty()).enumerate() {
            if i == 0 {
                acc.push_str(seg);
            } else {
                acc.push('\\');
                acc.push_str(seg);
            }
            parts.push((seg.to_string(), acc.clone()));
        }
        return parts;
    }

    let mut segs = normalized.split('\\').filter(|s| !s.is_empty());
    if let Some(drive) = segs.next() {
        let mut acc = if drive.ends_with(':') {
            format!("{drive}\\")
        } else {
            drive.to_string()
        };
        let label = if drive.ends_with(':') {
            format!("Local Disk ({drive})")
        } else {
            drive.to_string()
        };
        parts.push((label, acc.clone()));

        for seg in segs {
            if !acc.ends_with('\\') {
                acc.push('\\');
            }
            acc.push_str(seg);
            parts.push((seg.to_string(), acc.clone()));
        }
    }

    parts
}

/// Computes parent location for Up navigation (`Alt+Up` / Backspace).
pub fn parent_location(loc: &Location) -> Option<Location> {
    let Location::Dir(path) = loc else {
        return None;
    };
    let clean = strip_extended_length_prefix(path);
    let trimmed = clean.trim_end_matches(['\\', '/']);
    if trimmed.len() <= 2 && trimmed.ends_with(':') {
        return Some(Location::ThisPc);
    }
    if trimmed.starts_with("\\\\") {
        let without_prefix = trimmed.trim_start_matches('\\');
        if !without_prefix.contains('\\') {
            return Some(Location::ThisPc);
        }
    }
    if let Some(pos) = trimmed.rfind(['\\', '/']) {
        let parent = &trimmed[..pos];
        if parent.ends_with(':') {
            return Some(Location::Dir(format!("{parent}\\")));
        }
        if parent == "\\" || parent.is_empty() {
            return Some(Location::ThisPc);
        }
        return Some(Location::Dir(parent.to_string()));
    }
    Some(Location::ThisPc)
}

fn cmp_entries(a: &FileEntry, b: &FileEntry, field: SortField, order: SortOrder) -> Ordering {
    // Folders always precede files
    match b.is_dir.cmp(&a.is_dir) {
        Ordering::Equal => {}
        non_eq => return non_eq,
    }

    match field {
        SortField::Name => {
            let ord = natural_cmp(&a.name, &b.name);
            if order == SortOrder::Desc { ord.reverse() } else { ord }
        }
        SortField::Modified => {
            let ord = a.modified_secs.cmp(&b.modified_secs);
            let ord = if order == SortOrder::Desc { ord.reverse() } else { ord };
            ord.then_with(|| natural_cmp(&a.name, &b.name))
        }
        SortField::Type => {
            let ord = a
                .type_label
                .to_lowercase()
                .cmp(&b.type_label.to_lowercase());
            let ord = if order == SortOrder::Desc { ord.reverse() } else { ord };
            ord.then_with(|| natural_cmp(&a.name, &b.name))
        }
        SortField::Size => {
            let ord = a.size.cmp(&b.size);
            let ord = if order == SortOrder::Desc { ord.reverse() } else { ord };
            ord.then_with(|| natural_cmp(&a.name, &b.name))
        }
    }
}

/// Sorts & optionally groups entries and filters by substring in `filter_text`.
pub fn rebuild_filtered_indices(tab: &mut TabState) {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    rebuild_filtered_indices_at(tab, now_secs);
}

pub fn rebuild_filtered_indices_at(tab: &mut TabState, now_secs: i64) {
    let filter_lower = tab.filter_text.trim().to_lowercase();
    let mut indices: Vec<usize> = tab
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| filter_lower.is_empty() || e.name_lower.contains(&filter_lower))
        .map(|(i, _)| i)
        .collect();

    let field = tab.sort_field;
    let order = tab.sort_order;
    let group_by = tab.group_by;
    let entries = &tab.entries;

    if group_by == GroupBy::None {
        indices.sort_by(|&ia, &ib| cmp_entries(&entries[ia], &entries[ib], field, order));
        tab.display_rows = (0..indices.len())
            .map(|filtered_row| DisplayRow::Item { filtered_row })
            .collect();
        tab.filtered_indices = indices;
    } else {
        let tz_offset = local_utc_offset_secs();
        let now_local = now_secs + tz_offset;
        let mut groups: Vec<(u8, String, String, Vec<usize>)> = Vec::new();
        for ei in indices {
            let (rank, key, label) =
                group_info_for_entry(&entries[ei], group_by, now_local, tz_offset);
            if let Some(g) = groups.iter_mut().find(|g| g.1 == key) {
                g.3.push(ei);
            } else {
                groups.push((rank, key, label, vec![ei]));
            }
        }

        groups.sort_by(|ga, gb| match group_by {
            GroupBy::Modified => {
                if order == SortOrder::Desc {
                    ga.0.cmp(&gb.0)
                } else {
                    gb.0.cmp(&ga.0)
                }
            }
            GroupBy::Name => {
                if order == SortOrder::Asc {
                    ga.0.cmp(&gb.0)
                } else {
                    gb.0.cmp(&ga.0)
                }
            }
            GroupBy::Type => {
                let ord = natural_cmp(&ga.2, &gb.2);
                if order == SortOrder::Desc { ord.reverse() } else { ord }
            }
            GroupBy::Size => {
                if order == SortOrder::Desc {
                    // Largest first (6..=1), with Unspecified (0) at bottom
                    let ka = if ga.0 == 0 { 10u8 } else { 10 - ga.0 };
                    let kb = if gb.0 == 0 { 10u8 } else { 10 - gb.0 };
                    ka.cmp(&kb)
                } else {
                    ga.0.cmp(&gb.0)
                }
            }
            GroupBy::None => Ordering::Equal,
        });

        let mut filtered_indices = Vec::new();
        let mut display_rows = Vec::new();
        for (_, key, label, mut items) in groups {
            items.sort_by(|&ia, &ib| cmp_entries(&entries[ia], &entries[ib], field, order));
            let collapsed = tab.view_mode != ViewMode::ThumbnailGrid
                && tab.collapsed_groups.contains(&key);
            let count = items.len();
            display_rows.push(DisplayRow::GroupHeader {
                key,
                label,
                count,
                collapsed,
            });
            if !collapsed {
                for ei in items {
                    let filtered_row = filtered_indices.len();
                    filtered_indices.push(ei);
                    display_rows.push(DisplayRow::Item { filtered_row });
                }
            }
        }

        tab.filtered_indices = filtered_indices;
        tab.display_rows = display_rows;
    }

    tab.selected.retain(|idx| *idx < tab.filtered_indices.len());
    if let Some(f) = tab.focused_idx {
        if f >= tab.filtered_indices.len() {
            tab.focused_idx = tab.filtered_indices.len().checked_sub(1);
        }
    }
}

/// Pushes a new location onto the tab's history stacks.
pub fn navigate_history(tab: &mut TabState, target: Location) {
    if tab.location == target {
        return;
    }
    let old = std::mem::replace(&mut tab.location, target);
    tab.back_stack.push(old);
    tab.forward_stack.clear();
    tab.selected.clear();
    tab.anchor_idx = None;
    tab.focused_idx = None;
    tab.scroll_y = 0;
    tab.filter_text.clear();
    tab.collapsed_groups.clear();
}

pub fn go_back(tab: &mut TabState) -> bool {
    let Some(prev) = tab.back_stack.pop() else {
        return false;
    };
    let cur = std::mem::replace(&mut tab.location, prev);
    tab.forward_stack.push(cur);
    tab.selected.clear();
    tab.anchor_idx = None;
    tab.focused_idx = None;
    tab.scroll_y = 0;
    tab.filter_text.clear();
    tab.collapsed_groups.clear();
    true
}

pub fn go_forward(tab: &mut TabState) -> bool {
    let Some(next) = tab.forward_stack.pop() else {
        return false;
    };
    let cur = std::mem::replace(&mut tab.location, next);
    tab.back_stack.push(cur);
    tab.selected.clear();
    tab.anchor_idx = None;
    tab.focused_idx = None;
    tab.scroll_y = 0;
    tab.filter_text.clear();
    tab.collapsed_groups.clear();
    true
}

/// Selects a range `[a..=b]` (or single index) in `tab.selected`.
pub fn select_single(tab: &mut TabState, row: usize) {
    tab.selected.clear();
    tab.selected.insert(row);
    tab.anchor_idx = Some(row);
    tab.focused_idx = Some(row);
}

pub fn select_range(tab: &mut TabState, row: usize) {
    let anchor = tab.anchor_idx.unwrap_or(row);
    let (lo, hi) = if anchor <= row {
        (anchor, row)
    } else {
        (row, anchor)
    };
    tab.selected.clear();
    for i in lo..=hi {
        if i < tab.filtered_indices.len() {
            tab.selected.insert(i);
        }
    }
    tab.focused_idx = Some(row);
}

fn normalize_win_path(p: &str) -> String {
    let clean = strip_extended_length_prefix(p);
    let s = clean.trim().replace('/', "\\");
    if s.len() == 2 && s.as_bytes()[1] == b':' {
        return format!("{s}\\");
    }
    if s.len() > 3 || (s.starts_with("\\\\") && s.len() > 2) {
        s.trim_end_matches('\\').to_string()
    } else {
        s
    }
}

fn drive_or_share_root(p: &str) -> String {
    let norm = normalize_win_path(p);
    let lower = norm.to_ascii_lowercase();
    if lower.len() >= 2 && lower.as_bytes()[1] == b':' {
        return lower[..2].to_string();
    }
    if let Some(rest) = lower.strip_prefix("\\\\") {
        let mut parts = rest.split('\\').filter(|s| !s.is_empty());
        if let (Some(srv), Some(share)) = (parts.next(), parts.next()) {
            return format!("\\\\{srv}\\{share}");
        }
    }
    lower
}

/// Returns true when `src` and `dest_dir` reside on the same Windows drive letter or UNC share.
pub fn same_drive(src: &str, dest_dir: &str) -> bool {
    let r1 = drive_or_share_root(src);
    let r2 = drive_or_share_root(dest_dir);
    !r1.is_empty() && r1 == r2
}

/// Returns true if `src`'s immediate parent directory equals `dest_dir` (case-insensitive).
pub fn is_same_parent(src: &str, dest_dir: &str) -> bool {
    let norm_src = normalize_win_path(src);
    let norm_dest = normalize_win_path(dest_dir);
    let trimmed = norm_src.trim_end_matches('\\');
    let Some(pos) = trimmed.rfind('\\') else {
        return false;
    };
    let parent = &trimmed[..pos];
    let parent_norm = if parent.len() == 2 && parent.ends_with(':') {
        format!("{parent}\\")
    } else if parent.is_empty() || parent == "\\" {
        return false;
    } else {
        parent.to_string()
    };
    parent_norm.eq_ignore_ascii_case(&norm_dest)
}

/// Returns true if `dest_dir` is `src` itself or a subfolder inside `src`.
pub fn is_self_or_descendant(src: &str, dest_dir: &str) -> bool {
    let norm_src = normalize_win_path(src).to_ascii_lowercase();
    let norm_dest = normalize_win_path(dest_dir).to_ascii_lowercase();
    if norm_src == norm_dest {
        return true;
    }
    let prefix = if norm_src.ends_with('\\') {
        norm_src
    } else {
        format!("{norm_src}\\")
    };
    norm_dest.starts_with(&prefix)
}

pub fn selected_entries(tab: &TabState) -> Vec<&FileEntry> {
    let mut rows: Vec<usize> = tab.selected.iter().copied().collect();
    rows.sort_unstable();
    rows.into_iter()
        .filter_map(|r| tab.filtered_indices.get(r).and_then(|&ei| tab.entries.get(ei)))
        .collect()
}

/// Normalizes a Windows path and adds the extended-length `\\?\` (or `\\?\UNC\`) prefix
/// so Win32/std::fs operations succeed on paths exceeding 260 characters (`MAX_PATH`).
pub fn to_extended_length_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let norm = trimmed.replace('/', "\\");
    if is_wsl_root(&norm) {
        return norm;
    }
    if norm.starts_with("\\\\?\\") || norm.starts_with("\\\\.\\") {
        return norm;
    }
    if let Some(unc_rest) = norm.strip_prefix("\\\\") {
        let cleaned = collapse_dot_segments(unc_rest, false);
        return format!("\\\\?\\UNC\\{cleaned}");
    }
    let bytes = norm.as_bytes();
    if bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'\\')
    {
        let drive = &norm[..2];
        let rest = norm[2..].trim_start_matches('\\');
        let cleaned = collapse_dot_segments(rest, true);
        if cleaned.is_empty() {
            return format!("\\\\?\\{drive}\\");
        }
        return format!("\\\\?\\{drive}\\{cleaned}");
    }
    norm
}

/// Applies `\\?\` extended-length prefix only when the normalized path approaches or exceeds
/// `MAX_PATH` (248+ chars), leaving short paths clean for Shell APIs.
pub fn maybe_extended_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.starts_with('/') {
        return trimmed.to_string();
    }
    let norm = trimmed.replace('/', "\\");
    if norm.starts_with("\\\\?\\") || norm.starts_with("\\\\.\\") {
        return norm;
    }
    if norm.len() >= 248 {
        to_extended_length_path(&norm)
    } else {
        norm
    }
}

/// Strips `\\?\` or `\\?\UNC\` extended-length prefixes for UI display and Shell COM calls.
pub fn strip_extended_length_prefix(path: &str) -> String {
    if path.len() >= 8 && path.as_bytes()[..8].eq_ignore_ascii_case(b"\\\\?\\unc\\") {
        return format!("\\\\{}", &path[8..]);
    }
    if let Some(rest) = path.strip_prefix("\\\\?\\") {
        return rest.to_string();
    }
    path.to_string()
}

fn collapse_dot_segments(rest: &str, preserve_drive_root: bool) -> String {
    let mut stack: Vec<&str> = Vec::new();
    for seg in rest.split('\\') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            let min_len = if preserve_drive_root { 0 } else { 2 };
            if stack.len() > min_len {
                stack.pop();
            }
            continue;
        }
        stack.push(seg);
    }
    stack.join("\\")
}

pub fn rect_intersects(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> bool {
    a.0 < b.2 && a.2 > b.0 && a.1 < b.3 && a.3 > b.1
}

pub fn marquee_select_details(
    display_rows: &[DisplayRow],
    row_h: i32,
    sel_top: i32,
    sel_bot: i32,
) -> HashSet<usize> {
    let mut out = HashSet::new();
    let rh = row_h.max(1);
    let (top, bot) = if sel_top <= sel_bot {
        (sel_top, sel_bot)
    } else {
        (sel_bot, sel_top)
    };
    for (vis_idx, disp) in display_rows.iter().enumerate() {
        if let DisplayRow::Item { filtered_row } = disp {
            let item_top = (vis_idx as i32) * rh;
            let item_bot = item_top + rh;
            if top < item_bot && bot > item_top {
                out.insert(*filtered_row);
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn marquee_select_grid(
    total_items: usize,
    cols: usize,
    pad: i32,
    tile_w: i32,
    tile_h: i32,
    gap: i32,
    pane_left: i32,
    sel_rect: (i32, i32, i32, i32),
) -> HashSet<usize> {
    let mut out = HashSet::new();
    let c_count = cols.max(1);
    let row_step = (tile_h + gap).max(1);
    let col_step = (tile_w + gap).max(1);
    let (min_x, max_x) = if sel_rect.0 <= sel_rect.2 {
        (sel_rect.0, sel_rect.2)
    } else {
        (sel_rect.2, sel_rect.0)
    };
    let (min_y, max_y) = if sel_rect.1 <= sel_rect.3 {
        (sel_rect.1, sel_rect.3)
    } else {
        (sel_rect.3, sel_rect.1)
    };
    let norm = (min_x, min_y, max_x, max_y);
    for row in 0..total_items {
        let grid_row = (row / c_count) as i32;
        let col = (row % c_count) as i32;
        let tx = pane_left + pad + col * col_step;
        let ty = pad + grid_row * row_step;
        if rect_intersects((tx, ty, tx + tile_w, ty + tile_h), norm) {
            out.insert(row);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{format_size, format_unix_timestamp};

    fn entry(name: &str, is_dir: bool, size: u64) -> FileEntry {
        FileEntry {
            name: name.to_string(),
            name_lower: name.to_lowercase(),
            path: format!("C:\\test\\{name}"),
            is_dir,
            size,
            modified_secs: 1_700_000_000,
            modified_str: "2023-11-14 22:13".into(),
            type_label: if is_dir { "File folder".into() } else { "Text Document".into() },
            extension: String::new(),
            is_hidden: false,
        }
    }

    #[test]
    fn formats_sizes_and_dates() {
        assert_eq!(format_size(0), "0 KB");
        assert_eq!(format_size(12), "1 KB");
        assert_eq!(format_size(2048), "2 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_unix_timestamp(1_700_000_000), "2023-11-14 22:13");
    }

    #[test]
    fn builds_breadcrumbs_and_parents() {
        let parts = breadcrumb_parts(&Location::Dir("C:\\Projects\\rust-explorer".into()));
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0], ("This PC".into(), "__THIS_PC__".into()));
        assert_eq!(parts[1], ("Local Disk (C:)".into(), "C:\\".into()));
        assert_eq!(parts[3], ("rust-explorer".into(), "C:\\Projects\\rust-explorer".into()));

        assert_eq!(
            parent_location(&Location::Dir("C:\\Projects\\rust-explorer".into())),
            Some(Location::Dir("C:\\Projects".into()))
        );
        assert_eq!(
            parent_location(&Location::Dir("C:\\Projects".into())),
            Some(Location::Dir("C:\\".into()))
        );
        assert_eq!(
            parent_location(&Location::Dir("C:\\".into())),
            Some(Location::ThisPc)
        );
    }

    #[test]
    fn sorts_folders_first_and_filters() {
        let mut tab = TabState::new(Location::Dir("C:\\test".into()));
        tab.entries = vec![
            entry("zebra.txt", false, 50),
            entry("alpha_dir", true, 0),
            entry("beta.txt", false, 200),
        ];
        rebuild_filtered_indices(&mut tab);
        assert_eq!(tab.entries[tab.filtered_indices[0]].name, "alpha_dir");
        assert_eq!(tab.entries[tab.filtered_indices[1]].name, "beta.txt");
        assert_eq!(tab.entries[tab.filtered_indices[2]].name, "zebra.txt");

        tab.filter_text = "bet".into();
        rebuild_filtered_indices(&mut tab);
        assert_eq!(tab.filtered_indices.len(), 1);
        assert_eq!(tab.entries[tab.filtered_indices[0]].name, "beta.txt");
    }

    #[test]
    fn history_back_forward_roundtrips() {
        let mut tab = TabState::new(Location::ThisPc);
        navigate_history(&mut tab, Location::Dir("C:\\Projects".into()));
        navigate_history(&mut tab, Location::Dir("C:\\Projects\\quicksearch".into()));
        assert!(go_back(&mut tab));
        assert_eq!(tab.location, Location::Dir("C:\\Projects".into()));
        assert!(go_forward(&mut tab));
        assert_eq!(tab.location, Location::Dir("C:\\Projects\\quicksearch".into()));
    }

    #[test]
    fn drag_drop_path_guards_work() {
        assert!(same_drive(r"C:\Users\a.txt", r"c:\Projects\dest"));
        assert!(!same_drive(r"C:\Users\a.txt", r"D:\Backup"));
        assert!(same_drive(
            r"\\wsl.localhost\Ubuntu\home\a.txt",
            r"\\WSL.LOCALHOST\ubuntu\tmp"
        ));

        assert!(is_same_parent(r"C:\Projects\file.txt", r"C:\Projects\"));
        assert!(is_same_parent(r"C:\file.txt", r"C:\"));
        assert!(!is_same_parent(r"C:\Projects\sub\file.txt", r"C:\Projects"));

        assert!(is_self_or_descendant(r"C:\Projects\folder", r"C:\projects\folder"));
        assert!(is_self_or_descendant(r"C:\Projects\folder", r"C:\Projects\folder\sub\deep"));
        assert!(!is_self_or_descendant(r"C:\Projects\folder", r"C:\Projects\folder2"));
    }

    #[test]
    fn wsl_root_helpers_match_both_prefixes() {
        assert!(is_wsl_root(r"\\wsl.localhost"));
        assert!(is_wsl_root(r"\\WSL.LOCALHOST\"));
        assert!(is_wsl_root(r"\\wsl$"));
        assert!(!is_wsl_root(r"\\wsl.localhost\Ubuntu-24.04"));
        assert_eq!(wsl_root_prefix(r"\\wsl$"), r"\\wsl$");
        assert_eq!(wsl_root_prefix(r"\\wsl.localhost"), r"\\wsl.localhost");
    }

    #[test]
    fn downloads_defaults_and_natural_sort_work() {
        let dl = Location::Dir(r"C:\Users\alice\Downloads".into());
        assert!(is_downloads_location(&dl));
        assert_eq!(
            default_sort_for_location(&dl),
            (SortField::Modified, SortOrder::Desc)
        );
        assert_eq!(
            default_sort_for_location(&Location::Dir(r"C:\Projects".into())),
            (SortField::Name, SortOrder::Asc)
        );
        assert_eq!(default_order_for_field(SortField::Modified), SortOrder::Desc);
        assert_eq!(default_order_for_field(SortField::Size), SortOrder::Desc);
        assert_eq!(default_order_for_field(SortField::Name), SortOrder::Asc);

        assert_eq!(natural_cmp("file2.txt", "file10.txt"), Ordering::Less);
        assert_eq!(natural_cmp("item (2).zip", "item (10).zip"), Ordering::Less);
    }

    #[test]
    fn downloads_sorts_by_date_groups_like_windows_explorer() {
        let mut tab = TabState::new(Location::Dir(r"C:\Users\alice\Downloads".into()));
        assert_eq!(
            default_view_for_location(&tab.location),
            (SortField::Modified, SortOrder::Desc, GroupBy::Modified)
        );
        let now = 1_700_050_000; // 2023-11-15
        let mut today_file = entry("setup.exe", false, 1024);
        today_file.modified_secs = now - 600;
        let mut today_older_file = entry("archive.zip", false, 2048);
        today_older_file.modified_secs = now - 3600;
        let mut today_folder = entry("TodayDir", true, 0);
        today_folder.modified_secs = now - 7200;
        let mut old_folder = entry("OldFolder", true, 0);
        old_folder.modified_secs = now - 40 * 86_400;

        tab.entries = vec![old_folder, today_older_file, today_file, today_folder];
        rebuild_filtered_indices_at(&mut tab, now);
        let ordered: Vec<&str> = tab
            .filtered_indices
            .iter()
            .map(|&i| tab.entries[i].name.as_str())
            .collect();
        // Today bucket first (folder before files, newer file before older), then OldFolder
        assert_eq!(ordered, vec!["TodayDir", "setup.exe", "archive.zip", "OldFolder"]);
        assert_eq!(tab.display_rows.len(), 6);
        assert!(matches!(
            &tab.display_rows[0],
            DisplayRow::GroupHeader { label, count: 3, collapsed: false, .. } if label == "Today"
        ));
        assert!(matches!(
            &tab.display_rows[4],
            DisplayRow::GroupHeader { label, count: 1, collapsed: false, .. } if label == "Last month"
        ));

        // Collapsing "Today" hides its 3 items from filtered_indices and display_rows
        tab.collapsed_groups.insert("mod:0".to_string());
        rebuild_filtered_indices_at(&mut tab, now);
        assert_eq!(tab.filtered_indices.len(), 1);
        assert_eq!(tab.entries[tab.filtered_indices[0]].name, "OldFolder");
        assert!(matches!(
            &tab.display_rows[0],
            DisplayRow::GroupHeader { label, count: 3, collapsed: true, .. } if label == "Today"
        ));
    }

    #[test]
    fn group_by_name_type_and_size_work() {
        let mut tab = TabState::new(Location::Dir(r"C:\test".into()));
        tab.entries = vec![
            entry("1notes.txt", false, 500),
            entry("alpha.zip", false, 2_000_000),
            entry("zeta.txt", false, 0),
        ];
        tab.entries[1].type_label = "Compressed (zipped) Folder".into();

        tab.group_by = GroupBy::Name;
        rebuild_filtered_indices_at(&mut tab, 1_700_050_000);
        let name_headers: Vec<&str> = tab
            .display_rows
            .iter()
            .filter_map(|r| match r {
                DisplayRow::GroupHeader { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(name_headers, vec!["0–9", "A–H", "Q–Z"]);

        tab.group_by = GroupBy::Type;
        rebuild_filtered_indices_at(&mut tab, 1_700_050_000);
        let type_headers: Vec<&str> = tab
            .display_rows
            .iter()
            .filter_map(|r| match r {
                DisplayRow::GroupHeader { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            type_headers,
            vec!["Compressed (zipped) Folder", "Text Document"]
        );

        tab.group_by = GroupBy::Size;
        tab.sort_order = SortOrder::Desc;
        rebuild_filtered_indices_at(&mut tab, 1_700_050_000);
        let size_headers: Vec<&str> = tab
            .display_rows
            .iter()
            .filter_map(|r| match r {
                DisplayRow::GroupHeader { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            size_headers,
            vec!["Medium (1 – 128 MB)", "Tiny (0 – 16 KB)", "Empty (0 KB)"]
        );
    }

    #[test]
    fn extended_length_path_helpers_handle_long_and_unc_paths() {
        assert_eq!(
            to_extended_length_path(r"C:\Users\alice\docs\file.txt"),
            r"\\?\C:\Users\alice\docs\file.txt"
        );
        assert_eq!(
            to_extended_length_path("C:/Users/alice/./a/../b/file.txt"),
            r"\\?\C:\Users\alice\b\file.txt"
        );
        assert_eq!(
            to_extended_length_path(r"\\wsl.localhost\Ubuntu\home\alice"),
            r"\\?\UNC\wsl.localhost\Ubuntu\home\alice"
        );
        assert_eq!(
            to_extended_length_path(r"\\?\C:\Already\Extended"),
            r"\\?\C:\Already\Extended"
        );
        assert_eq!(
            to_extended_length_path(r"\\wsl.localhost"),
            r"\\wsl.localhost"
        );
        assert_eq!(to_extended_length_path("C:rel"), "C:rel");

        let short = r"C:\Projects\win-lite\file.txt";
        assert_eq!(maybe_extended_path(short), short);

        let long_seg = "a".repeat(260);
        let long_path = format!(r"C:\Projects\{long_seg}\deep.txt");
        let ext = maybe_extended_path(&long_path);
        assert!(ext.starts_with(r"\\?\C:\Projects\"));
        assert_eq!(strip_extended_length_prefix(&ext), long_path);
        assert_eq!(
            strip_extended_length_prefix(r"\\?\UNC\server\share\file.txt"),
            r"\\server\share\file.txt"
        );
        assert_eq!(
            strip_extended_length_prefix(r"\\?\unc\wsl.localhost\Ubuntu\home"),
            r"\\wsl.localhost\Ubuntu\home"
        );
    }

    #[test]
    fn dual_pane_state_toggles_and_tracks_active_pane() {
        use crate::model::{DualPaneState, ViewMode};
        let mut primary = TabState::new(Location::Dir(r"C:\Projects".into()));
        primary.view_mode = ViewMode::ThumbnailGrid;
        let mut dp = DualPaneState::new(primary);

        assert!(!dp.enabled);
        assert_eq!(dp.active_pane, 0);
        assert_eq!(dp.tab().location, Location::Dir(r"C:\Projects".into()));
        assert_eq!(dp.tab().view_mode, ViewMode::ThumbnailGrid);
        assert!(dp.inactive_pane_location().is_none());

        assert!(dp.toggle());
        assert!(dp.enabled);
        assert_eq!(dp.switch_active_pane(), 1);
        assert_eq!(dp.tab().location, Location::ThisPc);
        assert_eq!(
            dp.inactive_pane_location(),
            Some(Location::Dir(r"C:\Projects".into()))
        );

        dp.set_active_pane(0);
        assert_eq!(dp.active_pane, 0);
        assert!(!dp.toggle());
        assert_eq!(dp.active_pane, 0);
    }

    #[test]
    fn session_json_roundtrips_with_windows_paths() {
        use crate::model::{DualPaneState, SessionData, ViewMode};
        let mut left = TabState::new(Location::Dir(r#"C:\Projects\win-lite\a "quoted""#.into()));
        left.view_mode = ViewMode::ThumbnailGrid;
        left.sort_field = SortField::Modified;
        left.sort_order = SortOrder::Desc;
        left.group_by = GroupBy::Type;

        let mut dp = DualPaneState::new(left);
        dp.toggle();
        dp.panes[1].tabs[0].location = Location::Dir(r"\\wsl.localhost\Ubuntu\home".into());
        dp.active_pane = 1;

        let session = SessionData::from_dual_pane(&dp, true, true);
        let json = session.to_json();
        let parsed = SessionData::from_json(&json).expect("valid session json");
        assert_eq!(parsed, session);
        assert_eq!(parsed.panes[0].tabs[0].group_by, Some(GroupBy::Type));
        assert!(SessionData::from_json("{broken").is_none());

        // Legacy session JSON without group_by and with null restore_on_launch falls back cleanly
        let legacy = r#"{
          "version": 1,
          "restore_on_launch": null,
          "panes": [
            {"active_tab": 0, "tabs": [{"location": "C:\\Users\\alice\\Downloads", "view_mode": "details", "sort_field": "modified", "sort_order": "desc"}]},
            {"active_tab": 0, "tabs": []}
          ]
        }"#;
        let legacy_parsed = SessionData::from_json(legacy).expect("legacy json");
        assert!(legacy_parsed.restore_on_launch);
        assert_eq!(legacy_parsed.panes[0].tabs[0].group_by, None);
    }

    #[test]
    fn thumbnail_grid_ignores_collapsed_groups() {
        let mut tab = TabState::new(Location::Dir(r"C:\test".into()));
        tab.entries = vec![entry("alpha.txt", false, 100), entry("zeta.txt", false, 200)];
        tab.group_by = GroupBy::Name;
        tab.collapsed_groups.insert("name:1".to_string());

        rebuild_filtered_indices_at(&mut tab, 1_700_050_000);
        assert_eq!(tab.filtered_indices.len(), 1);
        assert_eq!(tab.entries[tab.filtered_indices[0]].name, "zeta.txt");

        tab.view_mode = ViewMode::ThumbnailGrid;
        rebuild_filtered_indices_at(&mut tab, 1_700_050_000);
        assert_eq!(tab.filtered_indices.len(), 2);
    }

    #[test]
    fn marquee_select_details_skips_group_headers() {
        let rows = vec![
            DisplayRow::GroupHeader {
                key: "g0".into(),
                label: "Group".into(),
                count: 2,
                collapsed: false,
            },
            DisplayRow::Item { filtered_row: 0 },
            DisplayRow::Item { filtered_row: 1 },
            DisplayRow::Item { filtered_row: 2 },
        ];
        // row_h = 30: header [0,30], item0 [30,60], item1 [60,90], item2 [90,120]
        let sel = marquee_select_details(&rows, 30, 10, 75);
        assert_eq!(sel, HashSet::from([0, 1]));
        let rev = marquee_select_details(&rows, 30, 105, 62);
        assert_eq!(rev, HashSet::from([1, 2]));
    }

    #[test]
    fn marquee_select_grid_selects_intersecting_tiles() {
        // 3 cols, pad=10, tile=100x100, gap=10, pane_left=0
        // row0: x=[10,110], [120,220], [230,330], y=[10,110]
        // row1: same x, y=[120,220]
        let sel = marquee_select_grid(6, 3, 10, 100, 100, 10, 0, (100, 80, 240, 140));
        assert_eq!(sel, HashSet::from([0, 1, 2, 3, 4, 5]));
        let single = marquee_select_grid(6, 3, 10, 100, 100, 10, 0, (130, 130, 150, 150));
        assert_eq!(single, HashSet::from([4]));
        let none = marquee_select_grid(6, 3, 10, 100, 100, 10, 0, (112, 10, 118, 110));
        assert!(none.is_empty());
    }
}
