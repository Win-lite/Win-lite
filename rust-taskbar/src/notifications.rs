use crate::win_util::{read_hkcu_dword, to_wide, write_hkcu_dword};
use rust_taskbar::config::Config;
use rust_taskbar::model::{
    format_clock_time, friendly_notification_app_name, parse_toast_xml_texts,
    should_keep_notification, NotificationEntry, NotificationSource,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows::core::{PCSTR, PCWSTR};
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetFileAttributesExW, GetFileExInfoStandard, ReadFile, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    WIN32_FILE_ATTRIBUTE_DATA,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime};

const HKCU_TASKBAR_SUBKEY: &str = "Software\\WinLite\\Taskbar";
const DND_VALUE_NAME: &str = "DoNotDisturb";
const MAX_LOCAL_NOTIFICATIONS: usize = 64;
const WINRT_ID_TAG: u64 = 0x8000_0000_0000_0000;
const WPN_ID_TAG: u64 = 0x4000_0000_0000_0000;

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_OPEN_READONLY: c_int = 1;
const SQLITE_OPEN_READWRITE: c_int = 2;

#[repr(C)]
struct Sqlite3 {
    _private: [u8; 0],
}

#[repr(C)]
struct Sqlite3Stmt {
    _private: [u8; 0],
}

type SqliteOpenV2 = unsafe extern "C" fn(
    filename: *const c_char,
    pp_db: *mut *mut Sqlite3,
    flags: c_int,
    z_vfs: *const c_char,
) -> c_int;
type SqliteClose = unsafe extern "C" fn(db: *mut Sqlite3) -> c_int;
type SqlitePrepareV2 = unsafe extern "C" fn(
    db: *mut Sqlite3,
    z_sql: *const c_char,
    n_byte: c_int,
    pp_stmt: *mut *mut Sqlite3Stmt,
    pz_tail: *mut *const c_char,
) -> c_int;
type SqliteStep = unsafe extern "C" fn(stmt: *mut Sqlite3Stmt) -> c_int;
type SqliteFinalize = unsafe extern "C" fn(stmt: *mut Sqlite3Stmt) -> c_int;
type SqliteColumnInt64 = unsafe extern "C" fn(stmt: *mut Sqlite3Stmt, col: c_int) -> i64;
type SqliteColumnText = unsafe extern "C" fn(stmt: *mut Sqlite3Stmt, col: c_int) -> *const u8;
type SqliteColumnBlob = unsafe extern "C" fn(stmt: *mut Sqlite3Stmt, col: c_int) -> *const c_void;
type SqliteColumnBytes = unsafe extern "C" fn(stmt: *mut Sqlite3Stmt, col: c_int) -> c_int;
type SqliteBindInt64 =
    unsafe extern "C" fn(stmt: *mut Sqlite3Stmt, idx: c_int, val: i64) -> c_int;
type SqliteBusyTimeout = unsafe extern "C" fn(db: *mut Sqlite3, ms: c_int) -> c_int;

struct WinSqliteApi {
    open_v2: SqliteOpenV2,
    close: SqliteClose,
    prepare_v2: SqlitePrepareV2,
    step: SqliteStep,
    finalize: SqliteFinalize,
    column_int64: SqliteColumnInt64,
    column_text: SqliteColumnText,
    column_blob: SqliteColumnBlob,
    column_bytes: SqliteColumnBytes,
    bind_int64: SqliteBindInt64,
    busy_timeout: SqliteBusyTimeout,
}

unsafe impl Send for WinSqliteApi {}
unsafe impl Sync for WinSqliteApi {}

static WIN_SQLITE: OnceLock<Option<WinSqliteApi>> = OnceLock::new();

fn winsqlite() -> Option<&'static WinSqliteApi> {
    WIN_SQLITE
        .get_or_init(|| unsafe {
            let dll_w = to_wide("winsqlite3.dll");
            let hmod = LoadLibraryW(PCWSTR(dll_w.as_ptr())).ok()?;
            macro_rules! load_sym {
                ($name:literal, $ty:ty) => {{
                    let sym = GetProcAddress(hmod, PCSTR(concat!($name, "\0").as_ptr()))?;
                    std::mem::transmute::<_, $ty>(sym)
                }};
            }
            Some(WinSqliteApi {
                open_v2: load_sym!("sqlite3_open_v2", SqliteOpenV2),
                close: load_sym!("sqlite3_close", SqliteClose),
                prepare_v2: load_sym!("sqlite3_prepare_v2", SqlitePrepareV2),
                step: load_sym!("sqlite3_step", SqliteStep),
                finalize: load_sym!("sqlite3_finalize", SqliteFinalize),
                column_int64: load_sym!("sqlite3_column_int64", SqliteColumnInt64),
                column_text: load_sym!("sqlite3_column_text", SqliteColumnText),
                column_blob: load_sym!("sqlite3_column_blob", SqliteColumnBlob),
                column_bytes: load_sym!("sqlite3_column_bytes", SqliteColumnBytes),
                bind_int64: load_sym!("sqlite3_bind_int64", SqliteBindInt64),
                busy_timeout: load_sym!("sqlite3_busy_timeout", SqliteBusyTimeout),
            })
        })
        .as_ref()
}

pub fn is_wpn_notif_id(id: u64) -> Option<i64> {
    if (id & WPN_ID_TAG) != 0 && (id & WINRT_ID_TAG) == 0 {
        Some((id & !WPN_ID_TAG) as i64)
    } else {
        None
    }
}

#[derive(Debug, Clone)]
struct WpnToastRow {
    wpn_id: i64,
    arrival_100ns: i64,
    app_name: String,
    title: String,
    body: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct DismissedWpnStore {
    dismissed_ids: HashSet<i64>,
    cleared_before_100ns: i64,
}

impl DismissedWpnStore {
    fn path() -> PathBuf {
        Config::data_dir().join("notif_dismissed.json")
    }

    fn load() -> Self {
        let p = Self::path();
        std::fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        let p = Self::path();
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string(self) {
            let _ = std::fs::write(&p, json);
        }
    }
}

struct TempFileGuard {
    paths: Vec<PathBuf>,
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        for p in &self.paths {
            let _ = std::fs::remove_file(p);
        }
    }
}

struct SqliteDbGuard {
    api: &'static WinSqliteApi,
    db: *mut Sqlite3,
}

impl Drop for SqliteDbGuard {
    fn drop(&mut self) {
        if !self.db.is_null() {
            unsafe {
                let _ = (self.api.close)(self.db);
            }
        }
    }
}

struct SqliteStmtGuard {
    api: &'static WinSqliteApi,
    stmt: *mut Sqlite3Stmt,
}

impl Drop for SqliteStmtGuard {
    fn drop(&mut self) {
        if !self.stmt.is_null() {
            unsafe {
                let _ = (self.api.finalize)(self.stmt);
            }
        }
    }
}

struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn file_meta(path: &Path) -> Option<(u64, u64)> {
    let wide = to_wide(&path.to_string_lossy());
    let mut info = WIN32_FILE_ATTRIBUTE_DATA::default();
    let ok = unsafe {
        GetFileAttributesExW(
            PCWSTR(wide.as_ptr()),
            GetFileExInfoStandard,
            &mut info as *mut _ as *mut c_void,
        )
    };
    if ok.is_err() {
        return None;
    }
    let mtime =
        ((info.ftLastWriteTime.dwHighDateTime as u64) << 32) | info.ftLastWriteTime.dwLowDateTime as u64;
    let size = ((info.nFileSizeHigh as u64) << 32) | info.nFileSizeLow as u64;
    Some((mtime, size))
}

fn copy_shared_read(src: &Path, dst: &Path) -> bool {
    let src_w = to_wide(&src.to_string_lossy());
    let handle = unsafe {
        CreateFileW(
            PCWSTR(src_w.as_ptr()),
            FILE_GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    };
    let Ok(h) = handle else {
        return false;
    };
    if h == INVALID_HANDLE_VALUE {
        return false;
    }
    let _hg = HandleGuard(h);

    let mut data: Vec<u8> = Vec::new();
    let mut buf = [0u8; 65536];
    loop {
        let mut read = 0u32;
        let ok = unsafe { ReadFile(h, Some(&mut buf), Some(&mut read), None) };
        if ok.is_err() {
            return false;
        }
        if read == 0 {
            break;
        }
        data.extend_from_slice(&buf[..read as usize]);
    }
    std::fs::write(dst, data).is_ok()
}

unsafe fn column_utf8(api: &WinSqliteApi, stmt: *mut Sqlite3Stmt, col: c_int) -> String {
    let ptr = (api.column_text)(stmt, col);
    if ptr.is_null() {
        return String::new();
    }
    let len = (api.column_bytes)(stmt, col);
    if len <= 0 {
        return String::new();
    }
    let bytes = std::slice::from_raw_parts(ptr, len as usize);
    String::from_utf8_lossy(bytes).into_owned()
}

unsafe fn column_blob_utf8(api: &WinSqliteApi, stmt: *mut Sqlite3Stmt, col: c_int) -> String {
    let ptr = (api.column_blob)(stmt, col) as *const u8;
    if ptr.is_null() {
        return String::new();
    }
    let len = (api.column_bytes)(stmt, col);
    if len <= 0 {
        return String::new();
    }
    let bytes = std::slice::from_raw_parts(ptr, len as usize);
    String::from_utf8_lossy(bytes).into_owned()
}

struct WpnDbReader {
    db_path: Option<PathBuf>,
    last_sig: Option<(Option<(u64, u64)>, Option<(u64, u64)>)>,
    cached_rows: Vec<WpnToastRow>,
}

impl WpnDbReader {
    fn new() -> Self {
        let db_path = std::env::var_os("LOCALAPPDATA").map(|base| {
            PathBuf::from(base)
                .join("Microsoft")
                .join("Windows")
                .join("Notifications")
                .join("wpndatabase.db")
        });
        Self {
            db_path,
            last_sig: None,
            cached_rows: Vec::new(),
        }
    }

    fn read_toasts(&mut self, now_100ns: i64) -> Option<&[WpnToastRow]> {
        let api = winsqlite()?;
        let db_path = self.db_path.as_ref()?;
        let wal_path = PathBuf::from(format!("{}-wal", db_path.to_string_lossy()));
        let shm_path = PathBuf::from(format!("{}-shm", db_path.to_string_lossy()));

        let db_meta = file_meta(db_path);
        db_meta?;
        let wal_meta = file_meta(&wal_path);
        let sig = (db_meta, wal_meta);

        if self.last_sig.as_ref() == Some(&sig) {
            return Some(&self.cached_rows);
        }

        let snap_dir = std::env::temp_dir().join("WinLite").join("wpn_snap");
        if std::fs::create_dir_all(&snap_dir).is_err() {
            return None;
        }
        let snap_db = snap_dir.join("wpndatabase.db");
        let snap_wal = snap_dir.join("wpndatabase.db-wal");
        let snap_shm = snap_dir.join("wpndatabase.db-shm");
        let _cleanup = TempFileGuard {
            paths: vec![snap_db.clone(), snap_wal.clone(), snap_shm.clone()],
        };

        if !copy_shared_read(db_path, &snap_db) {
            return None;
        }
        if wal_meta.is_some() {
            let _ = copy_shared_read(&wal_path, &snap_wal);
        }
        if file_meta(&shm_path).is_some() {
            let _ = copy_shared_read(&shm_path, &snap_shm);
        }

        let c_path = CString::new(snap_db.to_string_lossy().as_bytes()).ok()?;
        let mut db_ptr: *mut Sqlite3 = std::ptr::null_mut();
        let rc = unsafe {
            let r = (api.open_v2)(
                c_path.as_ptr(),
                &mut db_ptr,
                SQLITE_OPEN_READWRITE,
                std::ptr::null(),
            );
            if r != SQLITE_OK {
                if !db_ptr.is_null() {
                    let _ = (api.close)(db_ptr);
                    db_ptr = std::ptr::null_mut();
                }
                (api.open_v2)(
                    c_path.as_ptr(),
                    &mut db_ptr,
                    SQLITE_OPEN_READONLY,
                    std::ptr::null(),
                )
            } else {
                r
            }
        };
        if rc != SQLITE_OK || db_ptr.is_null() {
            return None;
        }
        let db_guard = SqliteDbGuard { api, db: db_ptr };
        unsafe {
            let _ = (api.busy_timeout)(db_guard.db, 100);
        }

        const SQL: &str = "SELECT n.Id, n.ArrivalTime, n.ExpiryTime, h.PrimaryId, a.AssetValue, n.Payload \
                           FROM Notification n \
                           LEFT JOIN NotificationHandler h ON n.HandlerId = h.RecordId \
                           LEFT JOIN HandlerAssets a ON a.HandlerId = h.RecordId AND a.AssetKey = 'DisplayName' \
                           WHERE n.Type = 'toast' AND (n.ExpiryTime = 0 OR n.ExpiryTime > ?1) \
                           ORDER BY n.ArrivalTime DESC \
                           LIMIT 50";
        let c_sql = CString::new(SQL).ok()?;
        let mut stmt_ptr: *mut Sqlite3Stmt = std::ptr::null_mut();
        let prc = unsafe {
            (api.prepare_v2)(
                db_guard.db,
                c_sql.as_ptr(),
                -1,
                &mut stmt_ptr,
                std::ptr::null_mut(),
            )
        };
        if prc != SQLITE_OK || stmt_ptr.is_null() {
            return None;
        }
        let stmt_guard = SqliteStmtGuard { api, stmt: stmt_ptr };
        unsafe {
            let _ = (api.bind_int64)(stmt_guard.stmt, 1, now_100ns);
        }

        let mut rows = Vec::new();
        loop {
            let step_rc = unsafe { (api.step)(stmt_guard.stmt) };
            if step_rc != SQLITE_ROW {
                break;
            }
            let wpn_id = unsafe { (api.column_int64)(stmt_guard.stmt, 0) };
            let arrival_100ns = unsafe { (api.column_int64)(stmt_guard.stmt, 1) };
            let primary_id = unsafe { column_utf8(api, stmt_guard.stmt, 3) };
            let display_raw = unsafe { column_utf8(api, stmt_guard.stmt, 4) };
            let payload_utf8 = unsafe { column_blob_utf8(api, stmt_guard.stmt, 5) };

            let display_opt = if display_raw.trim().is_empty() {
                None
            } else {
                Some(display_raw.as_str())
            };
            let app_name = friendly_notification_app_name(display_opt, &primary_id);
            let lines = parse_toast_xml_texts(&payload_utf8);
            let title = lines.first().cloned().unwrap_or_else(|| app_name.clone());
            let body = if lines.len() > 1 {
                lines[1..].join("\n")
            } else {
                String::new()
            };

            rows.push(WpnToastRow {
                wpn_id,
                arrival_100ns,
                app_name,
                title,
                body,
            });
        }

        self.cached_rows = rows;
        self.last_sig = Some(sig);
        Some(&self.cached_rows)
    }
}

/// Merged notification center state combining WinRT toast notifications (when packaged),
/// read-only `wpndatabase.db` toast snapshots (for unpackaged Win32), and local entries
/// (tray balloons, focus timer completions).
pub struct NotificationCenterState {
    pub items: Vec<NotificationEntry>,
    pub dnd_enabled: bool,
    pub winrt_available: bool,
    next_local_id: u64,
    winrt_items: Vec<NotificationEntry>,
    wpn_items: Vec<NotificationEntry>,
    local_items: Vec<NotificationEntry>,
    wpn_reader: WpnDbReader,
    dismissed: DismissedWpnStore,
    max_seen_arrival: i64,
}

impl Default for NotificationCenterState {
    fn default() -> Self {
        Self::new()
    }
}

impl NotificationCenterState {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            dnd_enabled: read_dnd_enabled(),
            winrt_available: false,
            next_local_id: 1,
            winrt_items: Vec::new(),
            wpn_items: Vec::new(),
            local_items: Vec::new(),
            wpn_reader: WpnDbReader::new(),
            dismissed: DismissedWpnStore::load(),
            max_seen_arrival: 0,
        }
    }

    /// Refreshes system toast notifications using WinRT `UserNotificationListener` when
    /// available, falling back seamlessly to `wpndatabase.db` snapshots for unpackaged runs.
    /// Returns `true` if `items`, `dnd_enabled`, or `winrt_available` changed.
    pub fn refresh_system_notifications(&mut self) -> bool {
        let prev_items = self.items.clone();
        let prev_avail = self.winrt_available;

        let (winrt_ok, winrt_list) = query_winrt_notifications();
        if winrt_ok {
            self.winrt_available = true;
            let mut active_ids = HashSet::with_capacity(winrt_list.len());
            let mut filtered = Vec::with_capacity(winrt_list.len());
            for (created_100ns, entry) in winrt_list {
                let raw_id = entry
                    .winrt_id
                    .map(|w| w as i64)
                    .unwrap_or(entry.id as i64);
                active_ids.insert(raw_id);
                if created_100ns > self.max_seen_arrival {
                    self.max_seen_arrival = created_100ns;
                }
                if should_keep_notification(
                    raw_id,
                    created_100ns,
                    &self.dismissed.dismissed_ids,
                    self.dismissed.cleared_before_100ns,
                ) {
                    filtered.push(entry);
                }
            }
            let prev_len = self.dismissed.dismissed_ids.len();
            self.dismissed
                .dismissed_ids
                .retain(|id| active_ids.contains(id));
            if self.dismissed.dismissed_ids.len() != prev_len {
                self.dismissed.save();
            }
            self.winrt_items = filtered;
            self.wpn_items.clear();
            self.rebuild_items();
            return self.winrt_available != prev_avail || self.items != prev_items;
        }

        self.winrt_available = false;
        self.winrt_items.clear();

        let now_100ns = current_filetime_100ns();
        let mut next_wpn = Vec::new();
        if let Some(rows) = self.wpn_reader.read_toasts(now_100ns) {
            let mut active_ids = HashSet::with_capacity(rows.len());
            for row in rows {
                active_ids.insert(row.wpn_id);
                if row.arrival_100ns > self.max_seen_arrival {
                    self.max_seen_arrival = row.arrival_100ns;
                }
                if !should_keep_notification(
                    row.wpn_id,
                    row.arrival_100ns,
                    &self.dismissed.dismissed_ids,
                    self.dismissed.cleared_before_100ns,
                ) {
                    continue;
                }
                next_wpn.push(NotificationEntry {
                    id: WPN_ID_TAG | (row.wpn_id as u64),
                    winrt_id: None,
                    app_name: row.app_name.clone(),
                    title: row.title.clone(),
                    body: row.body.clone(),
                    time_label: format_relative_time(row.arrival_100ns, now_100ns),
                    source: NotificationSource::WinRt,
                });
            }
            let prev_len = self.dismissed.dismissed_ids.len();
            self.dismissed.dismissed_ids.retain(|id| active_ids.contains(id));
            if self.dismissed.dismissed_ids.len() != prev_len {
                self.dismissed.save();
            }
        }
        self.wpn_items = next_wpn;
        self.rebuild_items();
        self.winrt_available != prev_avail || self.items != prev_items
    }

    pub fn push_local(
        &mut self,
        app_name: String,
        title: String,
        body: String,
        source: NotificationSource,
        time_label: String,
    ) -> u64 {
        let id = self.next_local_id;
        self.next_local_id = self.next_local_id.wrapping_add(1).max(1);
        self.local_items.insert(
            0,
            NotificationEntry {
                id,
                winrt_id: None,
                app_name,
                title,
                body,
                time_label,
                source,
            },
        );
        self.local_items.truncate(MAX_LOCAL_NOTIFICATIONS);
        self.rebuild_items();
        id
    }

    pub fn dismiss_local(&mut self, id: u64) {
        let prev = self.local_items.len();
        self.local_items.retain(|n| n.id != id);
        if self.local_items.len() != prev {
            self.rebuild_items();
        }
    }

    pub fn dismiss_winrt_cached(&mut self, winrt_id: u32) {
        if self.dismissed.dismissed_ids.insert(winrt_id as i64) {
            self.dismissed.save();
        }
        let prev = self.winrt_items.len();
        self.winrt_items.retain(|n| n.winrt_id != Some(winrt_id));
        if self.winrt_items.len() != prev {
            self.rebuild_items();
        }
    }

    pub fn dismiss_wpn(&mut self, wpn_id: i64) {
        if self.dismissed.dismissed_ids.insert(wpn_id) {
            self.dismissed.save();
        }
        let target_id = WPN_ID_TAG | (wpn_id as u64);
        let prev = self.wpn_items.len();
        self.wpn_items.retain(|n| n.id != target_id);
        if self.wpn_items.len() != prev {
            self.rebuild_items();
        }
    }

    pub fn clear_all(&mut self) {
        let cutoff = self.max_seen_arrival.max(current_filetime_100ns());
        if cutoff > self.dismissed.cleared_before_100ns {
            self.dismissed.cleared_before_100ns = cutoff;
        }
        self.dismissed.dismissed_ids.clear();
        self.dismissed.save();
        self.local_items.clear();
        self.winrt_items.clear();
        self.wpn_items.clear();
        self.rebuild_items();
    }

    fn rebuild_items(&mut self) {
        self.items.clear();
        self.items
            .reserve(self.local_items.len() + self.winrt_items.len() + self.wpn_items.len());
        self.items.extend(self.local_items.iter().cloned());
        self.items.extend(self.winrt_items.iter().cloned());
        self.items.extend(self.wpn_items.iter().cloned());
    }
}

/// Reads Do Not Disturb preference from `HKCU\Software\WinLite\Taskbar\DoNotDisturb`.
pub fn read_dnd_enabled() -> bool {
    read_hkcu_dword(HKCU_TASKBAR_SUBKEY, DND_VALUE_NAME).unwrap_or(0) != 0
}

/// Persists Do Not Disturb preference to `HKCU\Software\WinLite\Taskbar\DoNotDisturb`.
pub fn write_dnd_enabled(enabled: bool) {
    let _ = write_hkcu_dword(HKCU_TASKBAR_SUBKEY, DND_VALUE_NAME, u32::from(enabled));
}

/// Returns the current local time formatted concisely (e.g. `"11:20 PM"`).
pub fn format_current_time_short() -> String {
    let st = unsafe { GetLocalTime() };
    format_clock_time(st.wHour, st.wMinute, st.wSecond, false, false)
}

fn current_filetime_100ns() -> i64 {
    let ft = unsafe { GetSystemTimeAsFileTime() };
    ((ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64) as i64
}

fn format_relative_time(created_100ns: i64, now_100ns: i64) -> String {
    if now_100ns <= created_100ns {
        return "Just now".to_string();
    }
    let diff_secs = (now_100ns - created_100ns) / 10_000_000;
    if diff_secs < 60 {
        "Just now".to_string()
    } else if diff_secs < 3600 {
        format!("{}m ago", diff_secs / 60)
    } else if diff_secs < 86_400 {
        format!("{}h ago", diff_secs / 3600)
    } else {
        format!("{}d ago", diff_secs / 86_400)
    }
}

/// Queries active Windows toast notifications directly on the caller's MTA thread.
/// Never prompts for permission during background polling; returns `(false, [])` when access
/// is `Unspecified`, `Denied`, or unsupported on the host OS build.
pub fn query_winrt_notifications() -> (bool, Vec<(i64, NotificationEntry)>) {
    let Ok(listener) = UserNotificationListener::Current() else {
        return (false, Vec::new());
    };
    let Ok(status) = listener.GetAccessStatus() else {
        return (false, Vec::new());
    };
    if status != UserNotificationListenerAccessStatus::Allowed {
        return (false, Vec::new());
    }
    let Ok(op) = listener.GetNotificationsAsync(NotificationKinds::Toast) else {
        return (false, Vec::new());
    };
    let Ok(list) = op.get() else {
        return (false, Vec::new());
    };

    let toast_generic = KnownNotificationBindings::ToastGeneric().ok();
    let now_100ns = current_filetime_100ns();
    let len = list.Size().unwrap_or(0);
    let mut timestamped: Vec<(i64, NotificationEntry)> = Vec::with_capacity(len as usize);

    for i in 0..len {
        let Ok(un) = list.GetAt(i) else {
            continue;
        };
        let Ok(winrt_id) = un.Id() else {
            continue;
        };
        let created_100ns = un.CreationTime().map(|dt| dt.UniversalTime).unwrap_or(now_100ns);
        let app_name = un
            .AppInfo()
            .and_then(|a| a.DisplayInfo())
            .and_then(|d| d.DisplayName())
            .map(|s| s.to_string_lossy())
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Notification".to_string());

        let mut lines: Vec<String> = Vec::new();
        if let Some(binding_name) = toast_generic.as_ref() {
            if let Ok(binding) = un
                .Notification()
                .and_then(|n| n.Visual())
                .and_then(|v| v.GetBinding(binding_name))
            {
                if let Ok(texts) = binding.GetTextElements() {
                    let tlen = texts.Size().unwrap_or(0);
                    for j in 0..tlen {
                        if let Ok(t) = texts.GetAt(j).and_then(|el| el.Text()) {
                            let s = t.to_string_lossy();
                            let trimmed = s.trim();
                            if !trimmed.is_empty() {
                                lines.push(trimmed.to_string());
                            }
                        }
                    }
                }
            }
        }

        let title = lines
            .first()
            .cloned()
            .unwrap_or_else(|| app_name.clone());
        let body = if lines.len() > 1 {
            lines[1..].join("\n")
        } else {
            String::new()
        };

        timestamped.push((
            created_100ns,
            NotificationEntry {
                id: WINRT_ID_TAG | (winrt_id as u64),
                winrt_id: Some(winrt_id),
                app_name,
                title,
                body,
                time_label: format_relative_time(created_100ns, now_100ns),
                source: NotificationSource::WinRt,
            },
        ));
    }

    timestamped.sort_by(|a, b| b.0.cmp(&a.0));
    (true, timestamped)
}

/// Removes a single WinRT toast notification by ID on the caller's MTA thread.
pub fn dismiss_winrt_notification(winrt_id: u32) {
    if let Ok(listener) = UserNotificationListener::Current() {
        let _ = listener.RemoveNotification(winrt_id);
    }
}

/// Clears all WinRT toast notifications on the caller's MTA thread.
pub fn clear_winrt_notifications() {
    if let Ok(listener) = UserNotificationListener::Current() {
        let _ = listener.ClearNotifications();
    }
}
