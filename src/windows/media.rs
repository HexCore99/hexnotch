use crate::appearance::settings_directory;
use ::windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as WindowsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use ::windows::Storage::Streams::IRandomAccessStreamReference;
use chrono::Utc;
use std::hash::{DefaultHasher, Hash, Hasher};

use super::streams::read_image_stream;

pub struct SessionManager(WindowsSessionManager);

impl SessionManager {
    pub async fn connect() -> Option<Self> {
        let manager = WindowsSessionManager::RequestAsync().ok()?.await.ok()?;
        Some(Self(manager))
    }

    pub fn is_playing(&self) -> bool {
        self.0
            .GetCurrentSession()
            .and_then(|session| session.GetPlaybackInfo())
            .and_then(|playback| playback.PlaybackStatus())
            .is_ok_and(|status| status == PlaybackStatus::Playing)
    }

    pub async fn pause_current(&self) -> Option<()> {
        let session = self.0.GetCurrentSession().ok()?;
        let playback = session.GetPlaybackInfo().ok()?;
        if playback.PlaybackStatus().ok()? == PlaybackStatus::Playing
            && playback.Controls().ok()?.IsPauseEnabled().ok()?
        {
            session.TryPauseAsync().ok()?.await.ok()?;
        }
        Some(())
    }
}

#[derive(Clone, Copy)]
pub enum MediaAction {
    Previous,
    Play,
    Pause,
    Next,
}

#[derive(Clone)]
pub struct NowPlaying {
    session: Session,
    source_app: String,
    album: String,
    track_number: i32,
    thumbnail: Option<IRandomAccessStreamReference>,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_previous: bool,
    pub can_next: bool,
    seek_enabled: bool,
    pub timeline: Timeline,
    pub sampled_at: std::time::Instant,
    pub rate: f64,
}

impl NowPlaying {
    pub fn needs_zen_refresh(&self) -> bool {
        // Zen's default Windows install advertises its hashed AppUserModelID.
        is_zen(&self.source_app)
            && self.playing
            && self.can_pause
            && self.seek_enabled
            && self.timeline.duration == 0
    }

    pub async fn refresh_zen_timeline(
        &self,
        executor: &gpui::BackgroundExecutor,
        cancelled: &std::cell::Cell<bool>,
    ) {
        // Recheck the live session before interrupting it. A failed read or a
        // live stream with an unbounded end isn't the all-zero Zen bug.
        let status = || {
            self.session
                .GetPlaybackInfo()
                .and_then(|p| p.PlaybackStatus())
                .ok()
        };
        let Ok(t) = self.session.GetTimelineProperties() else {
            return;
        };
        if cancelled.get()
            || !self.needs_zen_refresh()
            || ![
                t.StartTime(),
                t.EndTime(),
                t.MinSeekTime(),
                t.MaxSeekTime(),
                t.Position(),
            ]
            .iter()
            .all(|v| v.as_ref().is_ok_and(|v| v.Duration == 0))
            || status() != Some(PlaybackStatus::Playing)
            || !self.send_action(MediaAction::Pause).await.unwrap_or(false)
        {
            return;
        }
        // Acceptance precedes the browser's state change. An immediate Play
        // can be ignored, leaving the track paused.
        for attempt in 0..30 {
            if cancelled.get() {
                return;
            }
            if status() == Some(PlaybackStatus::Paused) {
                break;
            }
            let delay = if attempt < 10 { 12 } else { 50 };
            executor
                .timer(std::time::Duration::from_millis(delay))
                .await;
        }
        if cancelled.get() || status() != Some(PlaybackStatus::Paused) {
            return;
        }
        // Don't let a stalled metadata request hold playback paused.
        let changed = futures_lite::future::or(
            async {
                let Ok(op) = self.session.TryGetMediaPropertiesAsync() else {
                    return false;
                };
                op.await
                    .and_then(|media| media.Title())
                    .is_ok_and(|title| !title.is_empty() && title.to_string() != self.title)
            },
            async {
                executor.timer(std::time::Duration::from_millis(100)).await;
                false
            },
        )
        .await;
        if !changed && !cancelled.get() && status() == Some(PlaybackStatus::Paused) {
            let _ = self.send_action(MediaAction::Play).await;
        }
    }

    pub async fn read(manager: &SessionManager) -> Option<Self> {
        let session = manager.0.GetCurrentSession().ok()?;
        let media = session.TryGetMediaPropertiesAsync().ok()?.await.ok()?;
        let playback = session.GetPlaybackInfo().ok()?;
        let controls = playback.Controls().ok()?;
        let playing = playback.PlaybackStatus().ok()? == PlaybackStatus::Playing;
        let rate = playback
            .PlaybackRate()
            .and_then(|rate| rate.Value())
            .ok()
            .filter(|rate| rate.is_finite() && *rate > 0.)
            .unwrap_or(1.0);
        let mut timeline = timeline(&session, playing, rate).unwrap_or_default();
        let seek_enabled = controls.IsPlaybackPositionEnabled().unwrap_or(false);
        timeline.can_seek = timeline.duration > 0 && seek_enabled;

        Some(Self {
            source_app: session
                .SourceAppUserModelId()
                .unwrap_or_default()
                .to_string(),
            session,
            album: media.AlbumTitle().unwrap_or_default().to_string(),
            track_number: media.TrackNumber().unwrap_or_default(),
            thumbnail: media.Thumbnail().ok(),
            title: media.Title().unwrap_or_default().to_string(),
            artist: media.Artist().unwrap_or_default().to_string(),
            playing,
            can_play: controls.IsPlayEnabled().unwrap_or(false),
            can_pause: controls.IsPauseEnabled().unwrap_or(false),
            can_previous: controls.IsPreviousEnabled().unwrap_or(false),
            timeline,
            seek_enabled,
            can_next: controls.IsNextEnabled().unwrap_or(false),
            sampled_at: std::time::Instant::now(),
            rate,
        })
    }

    pub fn same_track(&self, other: &Self) -> bool {
        self.source_app == other.source_app
            && self.title == other.title
            && self.artist == other.artist
            && self.album == other.album
            && self.track_number == other.track_number
    }

    pub fn position(&self, now: std::time::Instant) -> f64 {
        position_at(
            self.timeline.elapsed,
            self.timeline.duration,
            self.playing,
            self.rate,
            now.saturating_duration_since(self.sampled_at).as_secs_f64(),
        )
    }

    pub fn action_accepted(&mut self, action: MediaAction) {
        let playing = match action {
            MediaAction::Play => true,
            MediaAction::Pause => false,
            MediaAction::Previous | MediaAction::Next => return,
        };
        let now = std::time::Instant::now();
        self.timeline.elapsed = self.position(now);
        self.sampled_at = now;
        self.playing = playing;
    }

    pub fn reset_seek(&mut self) {
        self.timeline.sample = None;
    }

    pub fn continue_timeline(&mut self, previous: &Self) {
        if !self.same_track(previous) {
            return;
        }
        self.timeline.reconcile(
            previous.timeline,
            previous.position(self.sampled_at),
            self.playing && previous.playing,
        );
    }

    pub fn cache_key(&self) -> Option<u64> {
        if self.title.is_empty() || self.source_app.is_empty() {
            return None;
        }
        let mut hash = DefaultHasher::new();
        (
            &self.source_app,
            &self.title,
            &self.artist,
            &self.album,
            self.track_number,
        )
            .hash(&mut hash);
        Some(hash.finish())
    }

    pub fn should_save(&self, previous: Option<&Self>) -> bool {
        self.timeline.duration > 0
            && previous.is_none_or(|old| {
                !self.same_track(old)
                    || self.timeline.range != old.timeline.range
                    || self.playing != old.playing
                    || self.rate != old.rate
                    || (self.timeline.elapsed - old.position(self.sampled_at)).abs() > 2.
            })
    }

    pub fn snapshot(&self) -> Option<PlaybackSnapshot> {
        if self.timeline.duration == 0 {
            return None;
        }
        Some(PlaybackSnapshot {
            key: self.cache_key()?,
            saved_ms: Utc::now().timestamp_millis(),
            range: self.timeline.range,
            elapsed: self.position(std::time::Instant::now()),
            playing: self.playing,
            rate: self.rate,
        })
    }

    pub fn restore(&mut self, saved: PlaybackSnapshot) {
        if let Some(timeline) = saved.resume(
            Utc::now().timestamp_millis(),
            self.playing,
            self.seek_enabled,
        ) {
            self.timeline = timeline;
            self.sampled_at = std::time::Instant::now();
        }
    }

    pub fn has_same_artwork(&self, other: &Self) -> bool {
        self.same_track(other) && self.thumbnail.is_some() == other.thumbnail.is_some()
    }

    pub async fn read_artwork(&self) -> Option<(String, Vec<u8>)> {
        let stream = self.thumbnail.as_ref()?.OpenReadAsync().ok()?.await.ok()?;
        read_image_stream(stream, 8 * 1024 * 1024).await
    }

    pub fn source_name(&self) -> &str {
        let id = &self.source_app;
        if is_zen(id) {
            return "Zen";
        }
        if id.to_ascii_lowercase().contains("spotify") {
            return "Spotify";
        }
        let name = id.split(['_', '!']).next().unwrap_or_default();
        name.strip_suffix(".exe")
            .unwrap_or(name)
            .rsplit(['.', '\\'])
            .next()
            .unwrap_or_default()
    }

    pub async fn seek(&self, fraction: f32) -> ::windows::core::Result<bool> {
        if !self.timeline.can_seek {
            return Ok(false);
        }
        // Use the same range that produced the displayed slider.
        let (start, end) = self.timeline.range;
        let ticks =
            start + ((end - start) as f64 * f64::from(fraction.clamp(0., 1.))).round() as i64;
        self.session.TryChangePlaybackPositionAsync(ticks)?.await
    }

    pub async fn send_action(&self, action: MediaAction) -> ::windows::core::Result<bool> {
        match action {
            MediaAction::Previous => self.session.TrySkipPreviousAsync(),
            MediaAction::Play => self.session.TryPlayAsync(),
            MediaAction::Pause => self.session.TryPauseAsync(),
            MediaAction::Next => self.session.TrySkipNextAsync(),
        }?
        .await
    }
}

fn is_zen(id: &str) -> bool {
    id.eq_ignore_ascii_case("F0DC299D809B9700") || id.eq_ignore_ascii_case("zen.exe")
}

const TICKS_PER_SECOND: i64 = 10_000_000;

// One short-lived checkpoint for app restarts. Never persist titles or artwork.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct PlaybackSnapshot {
    key: u64,
    saved_ms: i64,
    range: (i64, i64),
    elapsed: f64,
    playing: bool,
    rate: f64,
}

impl PlaybackSnapshot {
    pub fn save(self) {
        if let Some(dir) = settings_directory()
            && let Ok(bytes) = serde_json::to_vec(&self)
            && std::fs::create_dir_all(&dir).is_ok()
        {
            let _ = std::fs::write(dir.join("playback.json"), bytes);
        }
    }

    pub fn load(key: u64) -> Option<Self> {
        let data = std::fs::read(settings_directory()?.join("playback.json")).ok()?;
        let saved: Self = serde_json::from_slice(&data).ok()?;
        (saved.key == key).then_some(saved)
    }

    fn resume(&self, now_ms: i64, playing: bool, can_seek: bool) -> Option<Timeline> {
        let age = now_ms.checked_sub(self.saved_ms)?;
        let duration = self.range.1.checked_sub(self.range.0)? / TICKS_PER_SECOND;
        if !(0..=900_000).contains(&age) || duration <= 0 || self.playing != playing {
            return None;
        }
        let elapsed = position_at(
            self.elapsed,
            duration as u64,
            playing,
            self.rate,
            age as f64 / 1000.,
        );
        (elapsed < duration as f64).then_some(Timeline {
            range: self.range,
            elapsed,
            duration: duration as u64,
            can_seek,
            sample: None,
        })
    }
}

#[derive(Clone, Copy, Default)]
pub struct Timeline {
    range: (i64, i64),
    sample: Option<(i64, i64)>,
    pub elapsed: f64,
    pub duration: u64,
    pub can_seek: bool,
}

impl Timeline {
    fn reconcile(&mut self, previous: Self, position: f64, still_playing: bool) {
        // A seek can briefly invalidate the Windows timeline. Preserve the
        // displayed clock and seek range until the provider publishes a new one.
        if self.duration == 0 && previous.duration > 0 {
            *self = previous;
            self.elapsed = position;
        } else if still_playing
            && self.duration == previous.duration
            && self.sample == previous.sample
        {
            self.elapsed = position;
        }
    }
}

fn timeline(session: &Session, playing: bool, rate: f64) -> ::windows::core::Result<Timeline> {
    // windows time start at 1601, chrono start at 1970. This line fixed that gap
    const WINDOWS_EPOCH_OFFSET_MS: i64 = 11_644_473_600_000;

    let timeline = session.GetTimelineProperties()?;
    let mut start = timeline.StartTime().map_or(0, |v| v.Duration);
    let mut end = timeline.EndTime().map_or(0, |v| v.Duration);
    if end <= start || end == i64::MAX {
        start = timeline.MinSeekTime().map_or(start, |v| v.Duration);
        end = timeline.MaxSeekTime().map_or(0, |v| v.Duration);
    }
    let Some(duration) = end.checked_sub(start).filter(|d| *d > 0 && end != i64::MAX) else {
        return Ok(Timeline::default());
    };
    let mut position = timeline.Position()?.Duration.saturating_sub(start);

    // Windows reports the position at the last update, which may be seconds old.
    let last_update = timeline
        .LastUpdatedTime()
        .map_or(0, |time| time.UniversalTime);
    let sample = (position, last_update);
    if playing && last_update > 0 {
        let now = (Utc::now().timestamp_millis() + WINDOWS_EPOCH_OFFSET_MS) * 10_000;
        let ticks_since_update = (now - last_update).max(0);
        position = position.saturating_add((ticks_since_update as f64 * rate) as i64);
    }

    Ok(Timeline {
        range: (start, end),
        sample: Some(sample),
        can_seek: false,
        elapsed: position.clamp(0, duration) as f64 / TICKS_PER_SECOND as f64,
        duration: (duration / TICKS_PER_SECOND) as u64,
    })
}

fn position_at(elapsed: f64, duration: u64, playing: bool, rate: f64, since_sample: f64) -> f64 {
    let advance = if playing { since_sample * rate } else { 0. };
    (elapsed + advance).clamp(0., duration as f64)
}

#[cfg(test)]
mod tests {
    use super::{PlaybackSnapshot, Timeline, position_at};

    #[test]
    fn zen_recovery_is_scoped_to_known_app_ids() {
        assert!(super::is_zen("F0DC299D809B9700"));
        assert!(super::is_zen("Zen.exe"));
        assert!(!super::is_zen("firefox.exe"));
        assert!(!super::is_zen("other-zen.exe"));
        assert!(!super::is_zen(""));
    }

    #[test]
    fn restart_recovers_the_clock_until_windows_reports_a_position() {
        let saved = PlaybackSnapshot {
            key: 123,
            saved_ms: 1000,
            range: (0, 3_100_000_000),
            elapsed: 155.,
            playing: true,
            rate: 1.5,
        };
        let bytes = serde_json::to_vec(&saved).unwrap();
        let saved: PlaybackSnapshot = serde_json::from_slice(&bytes).unwrap();
        let resumed = saved.resume(3000, true, true).unwrap();
        assert_eq!(resumed.elapsed, 158.);
        assert_eq!(resumed.duration, 310);
        assert!(resumed.can_seek);
        let mut reported = Timeline {
            sample: Some((50_000_000, 123)),
            elapsed: 5.,
            ..resumed
        };
        reported.reconcile(resumed, 159., true);
        assert_eq!(reported.elapsed, 5.);
        assert!(saved.resume(3000, false, true).is_none());
        assert!(saved.resume(999, true, true).is_none());
        assert!(saved.resume(200_000, true, true).is_none());
        let paused = PlaybackSnapshot {
            playing: false,
            ..saved
        };
        assert_eq!(paused.resume(4000, false, false).unwrap().elapsed, 155.);
        assert!(paused.resume(902_000, false, true).is_none());
    }

    #[test]
    fn seek_survives_missing_timeline_and_accepts_a_real_rewind() {
        let clicked = Timeline {
            range: (0, 3_100_000_000),
            sample: Some((140_000_000, 1)),
            elapsed: 155.,
            duration: 310,
            can_seek: true,
        };
        let mut empty = Timeline::default();
        empty.reconcile(clicked, 155.15, true);
        assert_eq!(empty.duration, 310);
        assert_eq!(empty.elapsed, 155.15);
        assert!(empty.can_seek);
        assert_eq!(empty.range, clicked.range);

        for second in 156..165 {
            let mut reopened = Timeline::default();
            reopened.reconcile(empty, second as f64, true);
            assert_eq!(reopened.elapsed, second as f64);
            assert_eq!(reopened.range, clicked.range);
            assert!(reopened.can_seek);
            empty = reopened;
        }
        let mut paused = Timeline::default();
        paused.reconcile(empty, 164., false);
        assert_eq!(paused.elapsed, 164.);
        let mut rewind = Timeline {
            sample: Some((0, 2)),
            elapsed: 0.,
            ..clicked
        };
        rewind.reconcile(empty, 156., true);
        assert_eq!(rewind.elapsed, 0.);
    }

    #[test]
    fn progress_freezes_on_pause_and_resumes_from_the_same_position() {
        let paused = position_at(14., 310, true, 1., 2.5);
        assert_eq!(paused, 16.5);
        let resumed = position_at(paused, 310, false, 1., 30.);
        assert_eq!(resumed, paused);
        assert_eq!(position_at(resumed, 310, true, 1., 1.), 17.5);
        assert_eq!(position_at(309., 310, true, 1.5, 2.), 310.);
    }
}
