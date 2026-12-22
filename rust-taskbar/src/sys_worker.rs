use crate::notifications::{self, NotificationCenterState};
use crate::sys_info::{self, CachedAudioEndpoint, CachedBrightness};
use parking_lot::{Condvar, Mutex};
use rust_taskbar::model::{
    AppAudioSession, BluetoothDeviceEntry, DisplayTopology, NotificationEntry,
    NotificationSource, SystemStatusSnapshot, WifiNetworkEntry,
};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicI32, AtomicIsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_APP_SYS_UPDATED: u32 = WM_APP + 30;
#[allow(dead_code)]
pub const WM_APP_TRAY_UPDATED: u32 = WM_APP + 31;
pub const WM_APP_NOTIFS_UPDATED: u32 = WM_APP + 32;
pub const WM_APP_SYNC_BAR_STATUS: u32 = WM_APP + 33;

const SLIDER_COALESCE_FAST: Duration = Duration::from_millis(16);
const SLIDER_COALESCE_DDC: Duration = Duration::from_millis(45);

#[derive(Debug, Clone)]
pub enum SysCmd {
    RefreshBarStatus,
    RefreshQuickSettingsSnapshot(isize),
    ToggleWifi,
    LoadWifiNetworks { rescan: bool },
    ConnectWifi(String),
    DisconnectWifi,
    ToggleBluetooth,
    LoadBluetoothDevices,
    ToggleBluetoothDevice {
        address: u64,
        connect: bool,
    },
    ToggleAirplane,
    CyclePowerMode,
    ToggleNightLight,
    ToggleHotspot,
    ToggleMute,
    AdjustVolumeDelta(f32),
    LoadAudioSessions,
    ToggleAppSessionMute(u32),
    MediaPlayPause,
    MediaNext,
    MediaPrev,
    RadioPlayStation(usize),
    RadioTogglePlayPause,
    RadioNextStation,
    RadioPrevStation,
    RadioStop,
    RadioSetVolume(u8),
    SyncRadioOnly,
    ApplyDisplayTopology(DisplayTopology),
    RefreshNotifications,
    DismissNotification {
        id: u64,
        winrt_id: Option<u32>,
    },
    ClearNotifications,
    SetDnd(bool),
    PushLocalNotification {
        app_name: String,
        title: String,
        body: String,
        source: NotificationSource,
    },
    FlushSliders,
    Shutdown,
}

#[derive(Debug, Clone, Default)]
pub struct SysCache {
    pub snapshot: SystemStatusSnapshot,
    pub wifi_networks: Vec<WifiNetworkEntry>,
    pub wifi_location_blocked: bool,
    pub bluetooth_devices: Vec<BluetoothDeviceEntry>,
    pub audio_sessions: Vec<AppAudioSession>,
    pub notifications: Vec<NotificationEntry>,
    pub dnd_enabled: bool,
    pub winrt_notifs_available: bool,
    pub loading_wifi: bool,
    pub loading_bluetooth: bool,
    pub busy_bt_address: Option<u64>,
    pub loading_audio: bool,
}

struct WakeState {
    queue: VecDeque<SysCmd>,
    pending_app_session: Option<(u32, f32)>,
    shutdown: bool,
    dirty: bool,
}

/// Handle to the persistent MTA background worker servicing audio, Wi-Fi, radios, brightness,
/// power mode, display topology, and notifications without ever blocking the UI thread.
pub struct SysWorkerHandle {
    cache: Arc<Mutex<SysCache>>,
    bar_hwnd: AtomicIsize,
    flyout_hwnd: AtomicIsize,
    pending_volume: AtomicI32,
    pending_brightness: AtomicI32,
    pending_brightness_hwnd: AtomicIsize,
    wake_mu: Mutex<WakeState>,
    wake_cv: Condvar,
    worker_thread: Mutex<Option<JoinHandle<()>>>,
}

impl SysWorkerHandle {
    pub fn spawn(bar_hwnd: HWND) -> Arc<Self> {
        let initial_dnd = notifications::read_dnd_enabled();
        let cache = Arc::new(Mutex::new(SysCache {
            dnd_enabled: initial_dnd,
            ..Default::default()
        }));
        let handle = Arc::new(Self {
            cache,
            bar_hwnd: AtomicIsize::new(bar_hwnd.0 as isize),
            flyout_hwnd: AtomicIsize::new(0),
            pending_volume: AtomicI32::new(-1),
            pending_brightness: AtomicI32::new(-1),
            pending_brightness_hwnd: AtomicIsize::new(0),
            wake_mu: Mutex::new(WakeState {
                queue: VecDeque::new(),
                pending_app_session: None,
                shutdown: false,
                dirty: false,
            }),
            wake_cv: Condvar::new(),
            worker_thread: Mutex::new(None),
        });

        let worker_ref = Arc::clone(&handle);
        let jh = std::thread::Builder::new()
            .name("rust-taskbar-sys-worker".to_string())
            .spawn(move || run_worker_loop(worker_ref))
            .ok();
        *handle.worker_thread.lock() = jh;
        handle
    }

    pub fn set_flyout_hwnd(&self, hwnd: HWND) {
        self.flyout_hwnd.store(hwnd.0 as isize, Ordering::Release);
    }

    pub fn cache(&self) -> Arc<Mutex<SysCache>> {
        Arc::clone(&self.cache)
    }

    pub fn send(&self, cmd: SysCmd) {
        let is_shutdown = matches!(cmd, SysCmd::Shutdown);
        {
            let mut st = self.wake_mu.lock();
            if is_shutdown {
                st.shutdown = true;
            }
            st.queue.push_back(cmd);
            st.dirty = true;
        }
        self.wake_cv.notify_one();
    }

    /// Coalesced master volume drag update (`0.0..=1.0` mapped to `0..=1000`).
    pub fn set_volume_drag(&self, frac: f32) {
        let milli = (frac.clamp(0.0, 1.0) * 1000.0).round() as i32;
        self.pending_volume.store(milli, Ordering::Release);
        {
            let mut st = self.wake_mu.lock();
            st.dirty = true;
        }
        self.wake_cv.notify_one();
    }

    /// Coalesced display brightness drag update (`0..=100`).
    pub fn set_brightness_drag(&self, hwnd: HWND, pct: u8) {
        self.pending_brightness_hwnd
            .store(hwnd.0 as isize, Ordering::Release);
        self.pending_brightness
            .store(pct.min(100) as i32, Ordering::Release);
        {
            let mut st = self.wake_mu.lock();
            st.dirty = true;
        }
        self.wake_cv.notify_one();
    }

    /// Coalesced per-application audio session volume drag update (`0.0..=1.0`).
    pub fn set_app_session_drag(&self, pid: u32, frac: f32) {
        {
            let mut st = self.wake_mu.lock();
            st.pending_app_session = Some((pid, frac.clamp(0.0, 1.0)));
            st.dirty = true;
        }
        self.wake_cv.notify_one();
    }

    pub fn shutdown(&self) {
        {
            let mut st = self.wake_mu.lock();
            if !st.shutdown {
                st.shutdown = true;
                st.queue.push_back(SysCmd::Shutdown);
                st.dirty = true;
            }
        }
        self.wake_cv.notify_one();

        let jh = self.worker_thread.lock().take();
        if let Some(handle) = jh {
            if handle.thread().id() != std::thread::current().id() {
                let _ = handle.join();
            }
        }
    }

    fn post_sys_updated(&self) {
        let bar = self.bar_hwnd.load(Ordering::Acquire);
        let fly = self.flyout_hwnd.load(Ordering::Acquire);
        post_msg(bar, WM_APP_SYS_UPDATED);
        if fly != 0 && fly != bar {
            post_msg(fly, WM_APP_SYS_UPDATED);
        }
    }

    fn post_notifs_updated(&self) {
        let bar = self.bar_hwnd.load(Ordering::Acquire);
        let fly = self.flyout_hwnd.load(Ordering::Acquire);
        post_msg(bar, WM_APP_NOTIFS_UPDATED);
        if fly != 0 && fly != bar {
            post_msg(fly, WM_APP_NOTIFS_UPDATED);
        }
    }

    fn post_sync_bar_status(&self) {
        let bar = self.bar_hwnd.load(Ordering::Acquire);
        post_msg(bar, WM_APP_SYNC_BAR_STATUS);
    }

    fn has_pending_slider(&self) -> bool {
        self.pending_volume.load(Ordering::Acquire) >= 0
            || self.pending_brightness.load(Ordering::Acquire) >= 0
    }
}

impl Drop for SysWorkerHandle {
    fn drop(&mut self) {
        let mut st = self.wake_mu.lock();
        if !st.shutdown {
            st.shutdown = true;
            st.queue.push_back(SysCmd::Shutdown);
            st.dirty = true;
            drop(st);
            self.wake_cv.notify_one();
        }
    }
}

fn post_msg(hwnd_raw: isize, msg: u32) {
    if hwnd_raw == 0 {
        return;
    }
    unsafe {
        let _ = PostMessageW(HWND(hwnd_raw as *mut _), msg, WPARAM(0), LPARAM(0));
    }
}

fn sync_notif_cache(cache: &Mutex<SysCache>, notif_state: &NotificationCenterState) {
    let mut g = cache.lock();
    g.notifications = notif_state.items.clone();
    g.dnd_enabled = notif_state.dnd_enabled;
    g.winrt_notifs_available = notif_state.winrt_available;
}

fn remaining_until(last: Option<Instant>, interval: Duration, now: Instant) -> Option<Duration> {
    let Some(prev) = last else {
        return None;
    };
    let elapsed = now.saturating_duration_since(prev);
    if elapsed < interval {
        Some(interval - elapsed)
    } else {
        None
    }
}

fn run_worker_loop(handle: Arc<SysWorkerHandle>) {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let mut audio = CachedAudioEndpoint::new();
    let mut bright = CachedBrightness::new();
    let mut media_ctrl = crate::media::CachedMediaController::new();
    let mut radio = crate::media::LofiRadioPlayer::new();
    let mut notif_state = NotificationCenterState::new();

    let mut last_vol_write: Option<Instant> = None;
    let mut last_bright_write: Option<Instant> = None;
    let mut last_app_vol_write: Option<Instant> = None;

    loop {
        let (cmds, pending_app_wait, should_exit) = {
            let mut st = handle.wake_mu.lock();
            loop {
                if !st.queue.is_empty() || st.shutdown {
                    let drained: Vec<SysCmd> = st.queue.drain(..).collect();
                    let exit = st.shutdown;
                    st.dirty = false;
                    break (drained, st.pending_app_session.is_some(), exit);
                }

                let now = Instant::now();
                let mut wait_dur: Option<Duration> = None;
                let mut consider = |d: Option<Duration>| {
                    if let Some(rem) = d {
                        wait_dur = Some(match wait_dur {
                            Some(cur) => cur.min(rem),
                            None => rem,
                        });
                    }
                };

                let vol_pending = handle.pending_volume.load(Ordering::Acquire) >= 0;
                let bright_pending = handle.pending_brightness.load(Ordering::Acquire) >= 0;
                let app_pending = st.pending_app_session.is_some();

                if vol_pending {
                    let rem = remaining_until(last_vol_write, SLIDER_COALESCE_FAST, now);
                    if rem.is_none() {
                        st.dirty = false;
                        break (Vec::new(), app_pending, false);
                    }
                    consider(rem);
                }
                if bright_pending {
                    let interval = if bright.is_fast_lcd() {
                        SLIDER_COALESCE_FAST
                    } else {
                        SLIDER_COALESCE_DDC
                    };
                    let rem = remaining_until(last_bright_write, interval, now);
                    if rem.is_none() {
                        st.dirty = false;
                        break (Vec::new(), app_pending, false);
                    }
                    consider(rem);
                }
                if app_pending {
                    let rem = remaining_until(last_app_vol_write, SLIDER_COALESCE_FAST, now);
                    if rem.is_none() {
                        st.dirty = false;
                        break (Vec::new(), true, false);
                    }
                    consider(rem);
                }

                st.dirty = false;
                if let Some(timeout) = wait_dur {
                    let _ = handle.wake_cv.wait_for(&mut st, timeout);
                } else {
                    handle.wake_cv.wait(&mut st);
                }
            }
        };

        let mut flush_now = should_exit;
        let mut exit_after = should_exit;

        for cmd in cmds {
            match cmd {
                SysCmd::FlushSliders => {
                    flush_now = true;
                }
                SysCmd::Shutdown => {
                    flush_now = true;
                    exit_after = true;
                }
                SysCmd::RefreshBarStatus => {
                    let (wifi, aud, bat, kb) = sys_info::query_bar_status_on_worker(&mut audio);
                    let media = media_ctrl.query();
                    let radio_st = radio.sync_state();
                    {
                        let mut g = handle.cache.lock();
                        g.snapshot.wifi = wifi;
                        g.snapshot.audio = aud;
                        g.snapshot.battery = bat;
                        g.snapshot.keyboard = kb;
                        g.snapshot.media = media;
                        g.snapshot.radio = radio_st;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::RefreshQuickSettingsSnapshot(hwnd_raw) => {
                    let snap = sys_info::query_snapshot_on_worker(
                        HWND(hwnd_raw as *mut _),
                        &mut audio,
                        &mut bright,
                    );
                    {
                        let mut g = handle.cache.lock();
                        let prev_media = std::mem::take(&mut g.snapshot.media);
                        let prev_radio = std::mem::take(&mut g.snapshot.radio);
                        g.snapshot = snap;
                        g.snapshot.media = prev_media;
                        g.snapshot.radio = prev_radio;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::ToggleWifi => {
                    let _ = sys_info::toggle_wifi_radio_inline();
                    std::thread::sleep(Duration::from_millis(250));
                    let wifi = sys_info::query_wifi();
                    let airplane = sys_info::query_airplane_mode();
                    let (nets, loc_blocked) = sys_info::list_wifi_networks(false);
                    {
                        let mut g = handle.cache.lock();
                        g.snapshot.wifi = wifi;
                        g.snapshot.airplane_mode = airplane;
                        g.wifi_networks = nets;
                        g.wifi_location_blocked = loc_blocked;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::LoadWifiNetworks { rescan } => {
                    {
                        handle.cache.lock().loading_wifi = true;
                    }
                    handle.post_sys_updated();
                    let wifi = sys_info::query_wifi();
                    let (nets, loc_blocked) = sys_info::list_wifi_networks(rescan);
                    {
                        let mut g = handle.cache.lock();
                        g.snapshot.wifi = wifi;
                        g.wifi_networks = nets;
                        g.wifi_location_blocked = loc_blocked;
                        g.loading_wifi = false;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::ConnectWifi(ssid) => {
                    if sys_info::connect_wifi_profile(&ssid) {
                        std::thread::sleep(Duration::from_millis(350));
                    } else {
                        sys_info::open_wifi_settings();
                    }
                    let wifi = sys_info::query_wifi();
                    let (nets, loc_blocked) = sys_info::list_wifi_networks(false);
                    {
                        let mut g = handle.cache.lock();
                        g.snapshot.wifi = wifi;
                        g.wifi_networks = nets;
                        g.wifi_location_blocked = loc_blocked;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::DisconnectWifi => {
                    let _ = sys_info::disconnect_wifi();
                    std::thread::sleep(Duration::from_millis(200));
                    let wifi = sys_info::query_wifi();
                    let (nets, loc_blocked) = sys_info::list_wifi_networks(false);
                    {
                        let mut g = handle.cache.lock();
                        g.snapshot.wifi = wifi;
                        g.wifi_networks = nets;
                        g.wifi_location_blocked = loc_blocked;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::ToggleBluetooth => {
                    let _ = sys_info::toggle_bluetooth_radio_inline();
                    std::thread::sleep(Duration::from_millis(250));
                    let (bt_on, bt_name, bt_count) = sys_info::query_bluetooth_summary_inline();
                    let devs = if bt_on {
                        sys_info::list_bluetooth_devices()
                    } else {
                        Vec::new()
                    };
                    {
                        let mut g = handle.cache.lock();
                        g.snapshot.bluetooth_on = bt_on;
                        g.snapshot.bluetooth_connected_name = bt_name;
                        g.snapshot.bluetooth_connected_count = bt_count;
                        g.bluetooth_devices = devs;
                    }
                    handle.post_sys_updated();
                }
                SysCmd::LoadBluetoothDevices => {
                    {
                        handle.cache.lock().loading_bluetooth = true;
                    }
                    handle.post_sys_updated();
                    let (bt_on, bt_name, bt_count) = sys_info::query_bluetooth_summary_inline();
                    let devs = if bt_on {
                        sys_info::list_bluetooth_devices()
                    } else {
                        Vec::new()
                    };
                    {
                        let mut g = handle.cache.lock();
                        g.snapshot.bluetooth_on = bt_on;
                        g.snapshot.bluetooth_connected_name = bt_name;
                        g.snapshot.bluetooth_connected_count = bt_count;
                        g.bluetooth_devices = devs;
                        g.loading_bluetooth = false;
                    }
                    handle.post_sys_updated();
                }
                SysCmd::ToggleBluetoothDevice { address, connect } => {
                    {
                        handle.cache.lock().busy_bt_address = Some(address);
                    }
                    handle.post_sys_updated();
                    let ok = sys_info::set_bluetooth_audio_connected(address, connect);
                    if ok {
                        std::thread::sleep(Duration::from_millis(700));
                        let (bt_on, bt_name, bt_count) = sys_info::query_bluetooth_summary_inline();
                        let devs = if bt_on {
                            sys_info::list_bluetooth_devices()
                        } else {
                            Vec::new()
                        };
                        {
                            let mut g = handle.cache.lock();
                            g.snapshot.bluetooth_on = bt_on;
                            g.snapshot.bluetooth_connected_name = bt_name;
                            g.snapshot.bluetooth_connected_count = bt_count;
                            g.bluetooth_devices = devs;
                            g.busy_bt_address = None;
                        }
                    } else {
                        sys_info::open_bluetooth_settings();
                        handle.cache.lock().busy_bt_address = None;
                    }
                    handle.post_sys_updated();
                }
                SysCmd::ToggleAirplane => {
                    let airplane = sys_info::toggle_airplane_in_place_inline();
                    let wifi = sys_info::query_wifi();
                    let bt = sys_info::query_bluetooth_enabled_inline();
                    {
                        let mut g = handle.cache.lock();
                        g.snapshot.airplane_mode = airplane;
                        g.snapshot.wifi = wifi;
                        g.snapshot.bluetooth_on = bt;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::CyclePowerMode => {
                    let cur = sys_info::query_power_mode()
                        .unwrap_or(rust_taskbar::model::PowerMode::Balanced);
                    let next = cur.next();
                    sys_info::set_power_mode(next);
                    let verified = sys_info::query_power_mode().or(Some(next));
                    {
                        handle.cache.lock().snapshot.power_mode = verified;
                    }
                    handle.post_sys_updated();
                }
                SysCmd::ToggleNightLight => {
                    let on = sys_info::toggle_night_light();
                    {
                        handle.cache.lock().snapshot.night_light_on = on;
                    }
                    handle.post_sys_updated();
                }
                SysCmd::ToggleHotspot => {
                    let on = sys_info::toggle_hotspot_inline();
                    {
                        handle.cache.lock().snapshot.hotspot_on = on;
                    }
                    handle.post_sys_updated();
                }
                SysCmd::ToggleMute => {
                    let aud = audio.toggle_mute();
                    {
                        handle.cache.lock().snapshot.audio = aud;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::AdjustVolumeDelta(delta) => {
                    let aud = audio.adjust_volume_delta(delta);
                    {
                        handle.cache.lock().snapshot.audio = aud;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::LoadAudioSessions => {
                    {
                        handle.cache.lock().loading_audio = true;
                    }
                    handle.post_sys_updated();
                    let sessions = sys_info::list_app_audio_sessions();
                    {
                        let mut g = handle.cache.lock();
                        g.audio_sessions = sessions;
                        g.loading_audio = false;
                    }
                    handle.post_sys_updated();
                }
                SysCmd::ToggleAppSessionMute(pid) => {
                    sys_info::toggle_app_session_mute(pid);
                    let sessions = sys_info::list_app_audio_sessions();
                    {
                        handle.cache.lock().audio_sessions = sessions;
                    }
                    handle.post_sys_updated();
                }
                SysCmd::MediaPlayPause => {
                    media_ctrl.toggle_play_pause();
                    std::thread::sleep(Duration::from_millis(120));
                    let media = media_ctrl.query();
                    {
                        handle.cache.lock().snapshot.media = media;
                    }
                    handle.post_sync_bar_status();
                }
                SysCmd::MediaNext => {
                    media_ctrl.next_track();
                    std::thread::sleep(Duration::from_millis(120));
                    let media = media_ctrl.query();
                    {
                        handle.cache.lock().snapshot.media = media;
                    }
                    handle.post_sync_bar_status();
                }
                SysCmd::MediaPrev => {
                    media_ctrl.prev_track();
                    std::thread::sleep(Duration::from_millis(120));
                    let media = media_ctrl.query();
                    {
                        handle.cache.lock().snapshot.media = media;
                    }
                    handle.post_sync_bar_status();
                }
                SysCmd::RadioPlayStation(idx) => {
                    let st = radio.play_station(idx);
                    {
                        handle.cache.lock().snapshot.radio = st;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::RadioTogglePlayPause => {
                    let st = radio.toggle_play_pause();
                    {
                        handle.cache.lock().snapshot.radio = st;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::RadioNextStation => {
                    let st = radio.next_station();
                    {
                        handle.cache.lock().snapshot.radio = st;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::RadioPrevStation => {
                    let st = radio.prev_station();
                    {
                        handle.cache.lock().snapshot.radio = st;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::RadioStop => {
                    let st = radio.stop();
                    {
                        handle.cache.lock().snapshot.radio = st;
                    }
                    handle.post_sys_updated();
                    handle.post_sync_bar_status();
                }
                SysCmd::RadioSetVolume(pct) => {
                    let st = radio.set_volume_pct(pct);
                    {
                        handle.cache.lock().snapshot.radio = st;
                    }
                    handle.post_sys_updated();
                }
                SysCmd::SyncRadioOnly => {
                    let radio_st = radio.sync_state();
                    let changed = {
                        let mut g = handle.cache.lock();
                        if g.snapshot.radio != radio_st {
                            g.snapshot.radio = radio_st;
                            true
                        } else {
                            false
                        }
                    };
                    if changed {
                        handle.post_sys_updated();
                        handle.post_sync_bar_status();
                    }
                }
                SysCmd::ApplyDisplayTopology(topo) => {
                    let _ = sys_info::set_display_topology(topo);
                    bright.reset_probe();
                }
                SysCmd::RefreshNotifications => {
                    if notif_state.refresh_system_notifications() {
                        sync_notif_cache(&handle.cache, &notif_state);
                        handle.post_notifs_updated();
                    }
                }
                SysCmd::DismissNotification { id, winrt_id } => {
                    if let Some(wid) = winrt_id {
                        notifications::dismiss_winrt_notification(wid);
                        notif_state.dismiss_winrt_cached(wid);
                    } else if let Some(wpn_id) = notifications::is_wpn_notif_id(id) {
                        notif_state.dismiss_wpn(wpn_id);
                    } else {
                        notif_state.dismiss_local(id);
                    }
                    sync_notif_cache(&handle.cache, &notif_state);
                    handle.post_notifs_updated();
                }
                SysCmd::ClearNotifications => {
                    if notif_state.winrt_available {
                        notifications::clear_winrt_notifications();
                    }
                    notif_state.clear_all();
                    sync_notif_cache(&handle.cache, &notif_state);
                    handle.post_notifs_updated();
                }
                SysCmd::SetDnd(enabled) => {
                    notifications::write_dnd_enabled(enabled);
                    notif_state.dnd_enabled = enabled;
                    sync_notif_cache(&handle.cache, &notif_state);
                    handle.post_notifs_updated();
                }
                SysCmd::PushLocalNotification {
                    app_name,
                    title,
                    body,
                    source,
                } => {
                    let time_label = notifications::format_current_time_short();
                    let _ = notif_state.push_local(app_name, title, body, source, time_label);
                    sync_notif_cache(&handle.cache, &notif_state);
                    handle.post_notifs_updated();
                }
            }
        }

        // Flush coalesced sliders if ready or forced.
        let now = Instant::now();
        let mut sys_changed = false;
        let mut bar_changed = false;

        if handle.has_pending_slider() || flush_now || pending_app_wait {
            let vol_ready = flush_now
                || remaining_until(last_vol_write, SLIDER_COALESCE_FAST, now).is_none();
            if vol_ready {
                let milli = handle.pending_volume.swap(-1, Ordering::AcqRel);
                if milli >= 0 {
                    let aud = audio.set_master_volume_fast((milli as f32) / 1000.0);
                    last_vol_write = Some(Instant::now());
                    {
                        handle.cache.lock().snapshot.audio = aud;
                    }
                    sys_changed = true;
                    bar_changed = true;
                }
            }

            let bright_interval = if bright.is_fast_lcd() {
                SLIDER_COALESCE_FAST
            } else {
                SLIDER_COALESCE_DDC
            };
            let bright_ready =
                flush_now || remaining_until(last_bright_write, bright_interval, now).is_none();
            if bright_ready {
                let pct = handle.pending_brightness.swap(-1, Ordering::AcqRel);
                if pct >= 0 {
                    let hwnd_raw = handle.pending_brightness_hwnd.load(Ordering::Acquire);
                    let applied = bright.set_brightness(HWND(hwnd_raw as *mut _), pct as u8);
                    last_bright_write = Some(Instant::now());
                    if let Some(val) = applied {
                        handle.cache.lock().snapshot.brightness_pct = Some(val);
                        sys_changed = true;
                    }
                }
            }

            let app_ready = flush_now
                || remaining_until(last_app_vol_write, SLIDER_COALESCE_FAST, now).is_none();
            if app_ready {
                let pending_app = handle.wake_mu.lock().pending_app_session.take();
                if let Some((pid, frac)) = pending_app {
                    sys_info::set_app_session_volume(pid, frac);
                    last_app_vol_write = Some(Instant::now());
                    {
                        let mut g = handle.cache.lock();
                        if let Some(sess) = g.audio_sessions.iter_mut().find(|s| s.pid == pid) {
                            sess.volume_pct = (frac.clamp(0.0, 1.0) * 100.0).round() as u8;
                            if frac > 0.0 {
                                sess.muted = false;
                            }
                        }
                    }
                    sys_changed = true;
                }
            }
        }

        if sys_changed && !exit_after {
            handle.post_sys_updated();
        }
        if bar_changed && !exit_after {
            handle.post_sync_bar_status();
        }

        if exit_after {
            let _ = radio.stop();
            break;
        }
    }

    drop(audio);
    if com_ok {
        unsafe { CoUninitialize() };
    }
}
