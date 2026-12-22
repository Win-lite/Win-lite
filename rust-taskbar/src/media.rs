//! Lightweight WinRT SMTC (GlobalSystemMediaTransportControls) controller.
//! Runs exclusively on the existing MTA `SysWorker` thread and never loads album-art bitmaps.

use crate::win_util::send_single_key;
use rust_taskbar::model::{MediaStatus, RadioStatus, LOFI_STATIONS};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{IInspectable, HSTRING};
use windows::Foundation::{TypedEventHandler, Uri};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Media::Core::MediaSource;
use windows::Media::Playback::{
    IMediaPlaybackSource, MediaPlaybackState, MediaPlayer, MediaPlayerAudioCategory,
    MediaPlayerFailedEventArgs,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
};

pub struct CachedMediaController {
    manager: Option<GlobalSystemMediaTransportControlsSessionManager>,
    init_attempted: bool,
}

impl Default for CachedMediaController {
    fn default() -> Self {
        Self::new()
    }
}

impl CachedMediaController {
    pub fn new() -> Self {
        Self {
            manager: None,
            init_attempted: false,
        }
    }

    fn ensure_manager(&mut self) -> Option<&GlobalSystemMediaTransportControlsSessionManager> {
        if !self.init_attempted {
            self.init_attempted = true;
            self.manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .ok()
                .and_then(|op| op.get().ok());
        }
        self.manager.as_ref()
    }

    fn current_session(&mut self) -> Option<GlobalSystemMediaTransportControlsSession> {
        let mgr = self.ensure_manager()?;
        mgr.GetCurrentSession().ok()
    }

    pub fn query(&mut self) -> MediaStatus {
        let Some(session) = self.current_session() else {
            return MediaStatus::default();
        };

        let status = session
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus())
            .ok();
        let is_playing = match status {
            Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing) => true,
            Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused) => false,
            _ => return MediaStatus::default(),
        };

        let source_aumid = session
            .SourceAppUserModelId()
            .map(|h| h.to_string())
            .unwrap_or_default();
        let source_app = friendly_source_app(&source_aumid);

        let (mut title, artist) = session
            .TryGetMediaPropertiesAsync()
            .ok()
            .and_then(|op| op.get().ok())
            .map(|props| {
                let t = props.Title().map(|h| h.to_string()).unwrap_or_default();
                let a = props.Artist().map(|h| h.to_string()).unwrap_or_default();
                (t.trim().to_string(), a.trim().to_string())
            })
            .unwrap_or_default();

        if title.is_empty() && artist.is_empty() {
            title = if !source_app.is_empty() {
                source_app.clone()
            } else if is_playing {
                "Playing".to_string()
            } else {
                "Paused".to_string()
            };
        }

        MediaStatus {
            active: true,
            is_playing,
            title,
            artist,
            source_app,
            source_aumid,
        }
    }

    pub fn toggle_play_pause(&mut self) {
        let ok = self
            .current_session()
            .and_then(|s| s.TryTogglePlayPauseAsync().ok())
            .and_then(|op| op.get().ok())
            .unwrap_or(false);
        if !ok {
            send_single_key(VK_MEDIA_PLAY_PAUSE);
        }
    }

    pub fn next_track(&mut self) {
        let ok = self
            .current_session()
            .and_then(|s| s.TrySkipNextAsync().ok())
            .and_then(|op| op.get().ok())
            .unwrap_or(false);
        if !ok {
            send_single_key(VK_MEDIA_NEXT_TRACK);
        }
    }

    pub fn prev_track(&mut self) {
        let ok = self
            .current_session()
            .and_then(|s| s.TrySkipPreviousAsync().ok())
            .and_then(|op| op.get().ok())
            .unwrap_or(false);
        if !ok {
            send_single_key(VK_MEDIA_PREV_TRACK);
        }
    }
}

fn friendly_source_app(aumid: &str) -> String {
    let trimmed = aumid.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("chrome") || low.contains("google.chrome") {
        return "Chrome".to_string();
    }
    if low.starts_with("msedge") || low.contains("microsoftedge") {
        return "Edge".to_string();
    }
    if low.contains("spotify") {
        return "Spotify".to_string();
    }
    if low.contains("brave") {
        return "Brave".to_string();
    }
    if low.contains("firefox") {
        return "Firefox".to_string();
    }
    if low.contains("vlc") {
        return "VLC".to_string();
    }
    let base = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .split('!')
        .next()
        .unwrap_or(trimmed)
        .split('_')
        .next()
        .unwrap_or(trimmed);
    base.strip_suffix(".exe")
        .or_else(|| base.strip_suffix(".EXE"))
        .unwrap_or(base)
        .trim()
        .to_string()
}

/// Lazy WinRT `MediaPlayer` for built-in 24/7 Lofi Radio streams.
/// Holds `None` until the user starts a station (**0 bytes** idle RAM) and calls
/// `Close()` + `trim_working_set()` on Stop. Automatically reconnects and rotates
/// through verified backup mirrors on network drops, `MediaEnded`, or stalls.
pub struct LofiRadioPlayer {
    player: Option<MediaPlayer>,
    current_source: Option<MediaSource>,
    status: RadioStatus,
    desired_playing: bool,
    mirror_idx: usize,
    retry_count: u32,
    next_retry_at: Option<Instant>,
    connect_started_at: Option<Instant>,
    buffering_since: Option<Instant>,
    last_position_100ns: i64,
    last_progress_at: Option<Instant>,
    playing_since: Option<Instant>,
    failed_flag: Arc<AtomicBool>,
    ended_flag: Arc<AtomicBool>,
}

const RETRY_BACKOFF_SECS: &[u64] = &[1, 2, 3, 5, 8, 12, 15];
const MAX_RETRIES: u32 = 12;
const CONNECT_GRACE: Duration = Duration::from_secs(3);
const STALL_TIMEOUT: Duration = Duration::from_secs(10);
const BUFFER_TIMEOUT: Duration = Duration::from_secs(12);
const STABLE_PLAY_RESET: Duration = Duration::from_secs(15);

impl Default for LofiRadioPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl LofiRadioPlayer {
    pub fn new() -> Self {
        Self {
            player: None,
            current_source: None,
            status: RadioStatus::default(),
            desired_playing: false,
            mirror_idx: 0,
            retry_count: 0,
            next_retry_at: None,
            connect_started_at: None,
            buffering_since: None,
            last_position_100ns: -1,
            last_progress_at: None,
            playing_since: None,
            failed_flag: Arc::new(AtomicBool::new(false)),
            ended_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    fn close_current_source(&mut self) {
        if let Some(mp) = self.player.as_ref() {
            let _ = mp.Pause();
            let _ = mp.SetSource(Option::<&IMediaPlaybackSource>::None);
        }
        if let Some(src) = self.current_source.take() {
            let _ = src.Close();
        }
    }

    fn drop_player(&mut self) {
        self.close_current_source();
        if let Some(mp) = self.player.take() {
            let _ = mp.Close();
            drop(mp);
        }
    }

    fn ensure_player(&mut self) -> Result<&MediaPlayer, String> {
        if self.player.is_none() {
            let mp = MediaPlayer::new().map_err(|e| format!("Audio init failed: {e}"))?;
            if let Ok(cm) = mp.CommandManager() {
                let _ = cm.SetIsEnabled(false);
            }
            let _ = mp.SetAudioCategory(MediaPlayerAudioCategory::Media);
            let _ = mp.SetAutoPlay(true);
            let _ = mp.SetRealTimePlayback(false);
            let _ = mp.SetVolume(self.status.volume_pct as f64 / 100.0);

            let fail_flag = Arc::clone(&self.failed_flag);
            let _ = mp.MediaFailed(&TypedEventHandler::<MediaPlayer, MediaPlayerFailedEventArgs>::new(
                move |_, _| {
                    fail_flag.store(true, Ordering::Release);
                    Ok(())
                },
            ));

            let end_flag = Arc::clone(&self.ended_flag);
            let _ = mp.MediaEnded(&TypedEventHandler::<MediaPlayer, IInspectable>::new(
                move |_, _| {
                    end_flag.store(true, Ordering::Release);
                    Ok(())
                },
            ));

            self.player = Some(mp);
        }
        self.player
            .as_ref()
            .ok_or_else(|| "Audio init failed".to_string())
    }

    fn open_stream(&mut self, idx: usize, mirror_idx: usize, recreate_player: bool) -> bool {
        let Some(station) = LOFI_STATIONS.get(idx) else {
            return false;
        };
        if recreate_player {
            self.drop_player();
        } else {
            self.close_current_source();
        }
        self.failed_flag.store(false, Ordering::Release);
        self.ended_flag.store(false, Ordering::Release);

        let url = station.stream_url(mirror_idx);
        let uri = match Uri::CreateUri(&HSTRING::from(url)) {
            Ok(u) => u,
            Err(e) => {
                self.status.error = format!("Invalid stream URL: {e}");
                return false;
            }
        };
        let src = match MediaSource::CreateFromUri(&uri) {
            Ok(s) => s,
            Err(e) => {
                self.status.error = format!("Stream open failed: {e}");
                return false;
            }
        };

        let vol = self.status.volume_pct as f64 / 100.0;
        if let Err(msg) = self.ensure_player() {
            let _ = src.Close();
            self.status.error = msg;
            return false;
        }
        let Some(mp) = self.player.as_ref() else {
            let _ = src.Close();
            return false;
        };

        let _ = mp.SetVolume(vol);
        if let Err(e) = mp.SetSource(&src) {
            let _ = src.Close();
            self.status.error = format!("Source error: {e}");
            return false;
        }
        if let Err(e) = mp.Play() {
            let _ = mp.SetSource(Option::<&IMediaPlaybackSource>::None);
            let _ = src.Close();
            self.status.error = format!("Play failed: {e}");
            return false;
        }

        let now = Instant::now();
        self.current_source = Some(src);
        self.connect_started_at = Some(now);
        self.buffering_since = Some(now);
        self.last_position_100ns = -1;
        self.last_progress_at = Some(now);
        self.playing_since = None;

        self.status.active_station = Some(idx);
        self.status.is_playing = true;
        self.status.is_buffering = true;
        self.status.error.clear();
        true
    }

    fn schedule_reconnect(&mut self, now: Instant) {
        self.retry_count = self.retry_count.saturating_add(1);
        if self.retry_count > MAX_RETRIES {
            self.desired_playing = false;
            self.next_retry_at = None;
            self.connect_started_at = None;
            self.buffering_since = None;
            self.playing_since = None;
            self.close_current_source();
            self.status.is_playing = false;
            self.status.is_buffering = false;
            self.status.is_reconnecting = false;
            self.status.error = "Stream disconnected — click to retry".to_string();
            return;
        }
        let delay_idx = (self.retry_count as usize - 1).min(RETRY_BACKOFF_SECS.len() - 1);
        let delay = Duration::from_secs(RETRY_BACKOFF_SECS[delay_idx]);
        self.next_retry_at = Some(now + delay);
        self.connect_started_at = None;
        self.buffering_since = None;
        self.playing_since = None;
        self.status.is_playing = true;
        self.status.is_buffering = true;
        self.status.is_reconnecting = true;
        self.status.error.clear();
    }

    pub fn play_station(&mut self, idx: usize) -> RadioStatus {
        if LOFI_STATIONS.get(idx).is_none() {
            return self.status.clone();
        }
        self.desired_playing = true;
        self.mirror_idx = 0;
        self.retry_count = 0;
        self.next_retry_at = None;
        self.status.active_station = Some(idx);
        self.status.is_reconnecting = false;
        self.status.error.clear();

        if !self.open_stream(idx, 0, false) {
            self.schedule_reconnect(Instant::now());
        }
        self.status.clone()
    }

    pub fn toggle_play_pause(&mut self) -> RadioStatus {
        if self.desired_playing {
            self.desired_playing = false;
            self.next_retry_at = None;
            self.connect_started_at = None;
            self.buffering_since = None;
            self.playing_since = None;
            self.failed_flag.store(false, Ordering::Release);
            self.ended_flag.store(false, Ordering::Release);
            self.close_current_source();
            self.status.is_playing = false;
            self.status.is_buffering = false;
            self.status.is_reconnecting = false;
            return self.status.clone();
        }
        let idx = self.status.active_station.unwrap_or(0);
        self.play_station(idx)
    }

    pub fn next_station(&mut self) -> RadioStatus {
        let len = LOFI_STATIONS.len();
        let next = self
            .status
            .active_station
            .map(|i| (i + 1) % len)
            .unwrap_or(0);
        self.play_station(next)
    }

    pub fn prev_station(&mut self) -> RadioStatus {
        let len = LOFI_STATIONS.len();
        let prev = self
            .status
            .active_station
            .map(|i| (i + len - 1) % len)
            .unwrap_or(0);
        self.play_station(prev)
    }

    pub fn stop(&mut self) -> RadioStatus {
        self.desired_playing = false;
        self.mirror_idx = 0;
        self.retry_count = 0;
        self.next_retry_at = None;
        self.connect_started_at = None;
        self.buffering_since = None;
        self.last_position_100ns = -1;
        self.last_progress_at = None;
        self.playing_since = None;
        self.failed_flag.store(false, Ordering::Release);
        self.ended_flag.store(false, Ordering::Release);

        let had_player = self.player.is_some();
        self.drop_player();
        if had_player {
            crate::win_util::trim_working_set();
        }
        self.status.active_station = None;
        self.status.is_playing = false;
        self.status.is_buffering = false;
        self.status.is_reconnecting = false;
        self.status.error.clear();
        self.status.clone()
    }

    pub fn set_volume_pct(&mut self, pct: u8) -> RadioStatus {
        let clamped = pct.min(100);
        self.status.volume_pct = clamped;
        if let Some(mp) = self.player.as_ref() {
            let _ = mp.SetVolume(clamped as f64 / 100.0);
        }
        self.status.clone()
    }

    pub fn sync_state(&mut self) -> RadioStatus {
        if !self.desired_playing {
            return self.status.clone();
        }
        let Some(idx) = self.status.active_station else {
            return self.status.clone();
        };
        let Some(station) = LOFI_STATIONS.get(idx) else {
            return self.status.clone();
        };
        let now = Instant::now();

        if let Some(retry_at) = self.next_retry_at {
            if now >= retry_at {
                self.next_retry_at = None;
                self.mirror_idx = (self.mirror_idx + 1) % station.url_count();
                let recreate = self.retry_count % 2 == 0;
                if !self.open_stream(idx, self.mirror_idx, recreate) {
                    self.schedule_reconnect(now);
                }
            }
            return self.status.clone();
        }

        let failed = self.failed_flag.swap(false, Ordering::AcqRel);
        let ended = self.ended_flag.swap(false, Ordering::AcqRel);
        if failed || ended {
            self.schedule_reconnect(now);
            return self.status.clone();
        }

        let mut reconnect_now = false;
        if let Some(mp) = self.player.as_ref() {
            if let Ok(sess) = mp.PlaybackSession() {
                if let Ok(st) = sess.PlaybackState() {
                    match st {
                        MediaPlaybackState::Playing => {
                            let pos = sess.Position().map(|t| t.Duration).unwrap_or(-1);
                            if pos != self.last_position_100ns {
                                self.last_position_100ns = pos;
                                self.last_progress_at = Some(now);
                                self.buffering_since = None;
                                if self.playing_since.is_none() {
                                    self.playing_since = Some(now);
                                }
                                if self
                                    .playing_since
                                    .map(|t| now.saturating_duration_since(t) >= STABLE_PLAY_RESET)
                                    .unwrap_or(false)
                                {
                                    self.retry_count = 0;
                                }
                                self.status.is_playing = true;
                                self.status.is_buffering = false;
                                self.status.is_reconnecting = false;
                                self.status.error.clear();
                            } else if self
                                .last_progress_at
                                .map(|t| now.saturating_duration_since(t) >= STALL_TIMEOUT)
                                .unwrap_or(false)
                            {
                                reconnect_now = true;
                            }
                        }
                        MediaPlaybackState::Opening | MediaPlaybackState::Buffering => {
                            self.status.is_playing = true;
                            self.status.is_buffering = true;
                            let since = *self.buffering_since.get_or_insert(now);
                            if now.saturating_duration_since(since) >= BUFFER_TIMEOUT {
                                reconnect_now = true;
                            }
                        }
                        MediaPlaybackState::None | MediaPlaybackState::Paused => {
                            let in_grace = self
                                .connect_started_at
                                .map(|t| now.saturating_duration_since(t) < CONNECT_GRACE)
                                .unwrap_or(false);
                            if in_grace {
                                self.status.is_playing = true;
                                self.status.is_buffering = true;
                            } else {
                                reconnect_now = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        if reconnect_now {
            self.schedule_reconnect(now);
        }
        self.status.clone()
    }
}
