use std::{
    collections::{HashMap, VecDeque},
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};

use common_structs::{MusicDownloadStatus, RepeatMode};
use flume::{unbounded, Receiver, Sender};
use log::{error, info, warn};
use player::{PlayError, Player, PlayerOptions};

use ytpapi2::{LikeStatus, YoutubeMusicVideoRef};

use crate::{
    consts::{CACHE_DIR, CONFIG},
    errors::{handle_error, handle_error_option},
    run_service,
    structures::{
        media::Media,
        sound_action::SoundAction,
        status_snapshot::{PlayerStatusSnapshot, PLAYER_STATUS},
    },
    systems::DOWNLOAD_MANAGER,
    term::{list_selector::ListSelector, playlist::PLAYER_RUNNING, ManagerMessage, Screens},
    DATABASE,
};

pub struct PlayerState {
    pub goto: Screens,
    pub list: Vec<YoutubeMusicVideoRef>,
    pub current: usize,
    pub rtcurrent: Option<YoutubeMusicVideoRef>,
    pub music_status: HashMap<String, MusicDownloadStatus>,
    pub list_selector: ListSelector,
    pub controls: Media,
    pub sink: Player,
    pub updater: Sender<ManagerMessage>,
    pub soundaction_sender: Sender<SoundAction>,
    pub soundaction_receiver: Receiver<SoundAction>,
    pub stream_error_receiver: Receiver<PlayError>,
    pub repeat_mode: RepeatMode,
    pub shuffle_enabled: bool,
    pub autoplay_enabled: bool,
    pub playlist_name: Option<String>,
    pub liked_status: HashMap<String, LikeStatus>,
    #[allow(dead_code)]
    pub queue_filter: String,
    #[allow(dead_code)]
    pub filtering_queue: bool,
    pub(crate) last_download_list: Vec<String>,
    /// Last song started from its partial download, so it isn't restarted.
    streamed: Option<String>,
    /// Original queue order saved when enabling non-destructive shuffle.
    pub(crate) unshuffled_list: Option<Vec<YoutubeMusicVideoRef>>,
    /// One-shot seek position applied once the next track starts playing.
    pub(crate) pending_seek: Option<Duration>,
    /// Seed track for which autoplay radio was already requested.
    last_radio_seed: Option<String>,
    /// Last time the session was persisted while actively playing.
    last_session_save: Instant,
}

/// Downloaded bytes needed before a song plays while downloading
/// (about 30s of YouTube's 128kbps audio).
const MIN_STREAM_BYTES: u64 = 512 * 1024;

/// Interval for periodic session persistence while playing.
const SESSION_SAVE_INTERVAL: Duration = Duration::from_secs(15);

/// Number of upcoming queue tracks protected from LRU cache eviction.
const LRU_PROTECTED_LOOKAHEAD: usize = 16;

/// Pure calculation of the next queue index when a track finishes naturally.
pub(crate) fn advance_after_track_finished(
    current: usize,
    list_len: usize,
    repeat_mode: RepeatMode,
) -> usize {
    if list_len == 0 {
        return 0;
    }
    match repeat_mode {
        RepeatMode::One => current.min(list_len - 1),
        RepeatMode::All => (current + 1) % list_len,
        RepeatMode::Off => (current + 1).min(list_len),
    }
}

/// Computes the canonical playback state string for `PlayerStatusSnapshot`.
pub(crate) fn compute_playback_state(
    is_finished: bool,
    is_paused: bool,
    is_buffering: bool,
) -> &'static str {
    if !is_finished {
        if is_paused {
            "paused"
        } else {
            "playing"
        }
    } else if is_buffering {
        "buffering"
    } else {
        "stopped"
    }
}

pub(crate) struct StatusSnapshotParams<'a> {
    pub is_finished: bool,
    pub is_paused: bool,
    pub is_buffering: bool,
    pub current_track: Option<&'a YoutubeMusicVideoRef>,
    pub elapsed_secs: u64,
    pub duration_secs: u64,
    pub volume: u8,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat_mode: RepeatMode,
    pub autoplay: bool,
    pub queue_index: usize,
    pub queue_len: usize,
    pub audio_device: Option<String>,
}

pub(crate) fn build_status_snapshot(params: StatusSnapshotParams<'_>) -> PlayerStatusSnapshot {
    let state = compute_playback_state(params.is_finished, params.is_paused, params.is_buffering);
    PlayerStatusSnapshot {
        state: state.to_string(),
        title: params.current_track.map(|v| v.title.clone()),
        author: params.current_track.map(|v| v.author.clone()),
        album: params.current_track.map(|v| v.album.clone()),
        video_id: params.current_track.map(|v| v.video_id.clone()),
        elapsed_secs: if params.is_finished {
            0
        } else {
            params.elapsed_secs
        },
        duration_secs: params.duration_secs,
        volume: params.volume,
        muted: params.muted,
        shuffle: params.shuffle,
        repeat: params.repeat_mode.as_str().to_string(),
        autoplay: params.autoplay,
        queue_index: params.queue_index,
        queue_len: params.queue_len,
        audio_device: params.audio_device,
    }
}

impl PlayerState {
    fn new(
        soundaction_sender: Sender<SoundAction>,
        soundaction_receiver: Receiver<SoundAction>,
        updater: Sender<ManagerMessage>,
    ) -> Self {
        let (stream_error_sender, stream_error_receiver) = unbounded::<PlayError>();
        let sink = handle_error_option(
            &updater,
            "player creation error",
            Player::new(
                stream_error_sender,
                PlayerOptions::new(CONFIG.player.initial_volume),
            ),
        )
        .unwrap();
        Self {
            controls: Media::new(updater.clone(), soundaction_sender.clone()),
            soundaction_receiver,
            list_selector: ListSelector::default(),
            music_status: HashMap::new(),
            updater,
            stream_error_receiver,
            soundaction_sender,
            sink,
            goto: Screens::Playlist,
            list: Vec::new(),
            current: 0,
            rtcurrent: None,
            repeat_mode: RepeatMode::Off,
            shuffle_enabled: CONFIG.player.shuffle,
            autoplay_enabled: CONFIG.global.autoplay,
            playlist_name: None,
            liked_status: HashMap::new(),
            queue_filter: String::new(),
            filtering_queue: false,
            last_download_list: Vec::new(),
            streamed: None,
            unshuffled_list: None,
            pending_seek: None,
            last_radio_seed: None,
            last_session_save: Instant::now(),
        }
    }

    pub fn current(&self) -> Option<&YoutubeMusicVideoRef> {
        self.relative_current(0)
    }

    pub fn relative_current(&self, n: isize) -> Option<&YoutubeMusicVideoRef> {
        self.list.get(self.current.saturating_add_signed(n))
    }

    pub fn set_relative_current(&mut self, n: isize) {
        self.current = self.current.saturating_add_signed(n);
    }

    pub fn reset_streamed(&mut self) {
        self.streamed = None;
    }

    pub(crate) fn reset_radio_seed(&mut self) {
        self.last_radio_seed = None;
    }

    pub(crate) fn send_toast(&self, msg: impl Into<String>) {
        let _ = self.updater.send(ManagerMessage::Toast(msg.into()));
    }

    pub fn is_current_download_failed(&self) -> bool {
        self.current()
            .as_ref()
            .map(|x| {
                self.music_status.get(&x.video_id) == Some(&MusicDownloadStatus::DownloadFailed)
            })
            .unwrap_or(false)
    }

    pub fn is_current_downloaded(&self) -> bool {
        self.current()
            .as_ref()
            .map(|x| self.music_status.get(&x.video_id) == Some(&MusicDownloadStatus::Downloaded))
            .unwrap_or(false)
    }

    pub fn is_buffering_current(&self) -> bool {
        if !self.sink.is_finished() {
            return false;
        }
        self.current().is_some_and(|x| {
            matches!(
                self.music_status.get(&x.video_id),
                Some(MusicDownloadStatus::NotDownloaded | MusicDownloadStatus::Downloading(_))
            )
        })
    }

    pub fn save_session(&self) {
        if self.list.is_empty() {
            return;
        }
        let session = database::SessionState {
            volume: self.sink.volume_percent(),
            muted: self.sink.is_muted(),
            shuffle: self.shuffle_enabled,
            repeat_mode: self.repeat_mode.as_str().to_string(),
            autoplay: self.autoplay_enabled,
            playlist_name: self.playlist_name.clone(),
            queue: self.list.clone(),
            current_index: self.current.min(self.list.len().saturating_sub(1)),
            elapsed_secs: self.sink.elapsed().as_secs(),
            audio_device: self.sink.current_device_name().map(str::to_owned),
        };
        if let Err(err) = session.save(&CACHE_DIR) {
            warn!("Failed to save session: {err}");
        }
    }

    fn on_track_started(&mut self, video: &YoutubeMusicVideoRef) {
        self.save_session();
        self.last_session_save = Instant::now();

        let video_id = video.video_id.clone();
        let mut protected_ids: Vec<String> = self
            .list
            .iter()
            .skip(self.current)
            .take(LRU_PROTECTED_LOOKAHEAD)
            .map(|v| v.video_id.clone())
            .collect();
        if !protected_ids.iter().any(|id| id == &video_id) {
            protected_ids.push(video_id.clone());
        }

        let max_cache_mb = CONFIG.global.max_cache_size_mb;
        run_service(async move {
            let _ = tokio::task::spawn_blocking(move || {
                database::touch_video(&CACHE_DIR, &video_id);
                if max_cache_mb > 0 {
                    let report =
                        database::enforce_cache_limit(&CACHE_DIR, max_cache_mb, &protected_ids);
                    if !report.evicted_video_ids.is_empty() {
                        info!(
                            "LRU evicted {} tracks (freed {} bytes, remaining {} bytes)",
                            report.evicted_video_ids.len(),
                            report.freed_bytes,
                            report.remaining_bytes
                        );
                        DATABASE.remove_video_ids(&report.evicted_video_ids);
                    }
                }
            })
            .await;
        });
    }

    fn update_status_snapshot(&self) {
        let snapshot = build_status_snapshot(StatusSnapshotParams {
            is_finished: self.sink.is_finished(),
            is_paused: self.sink.is_paused(),
            is_buffering: self.is_buffering_current(),
            current_track: self.current(),
            elapsed_secs: self.sink.elapsed().as_secs(),
            duration_secs: self.sink.duration().map(|d| d as u64).unwrap_or(0),
            volume: self.sink.volume_percent(),
            muted: self.sink.is_muted(),
            shuffle: self.shuffle_enabled,
            repeat_mode: self.repeat_mode,
            autoplay: self.autoplay_enabled,
            queue_index: self.current,
            queue_len: self.list.len(),
            audio_device: self.sink.current_device_name().map(str::to_owned),
        });
        if let Ok(mut guard) = PLAYER_STATUS.write() {
            *guard = snapshot;
        }
    }

    pub fn update(&mut self) {
        PLAYER_RUNNING.store(self.current().is_some(), Ordering::SeqCst);
        self.update_controls();
        self.handle_stream_errors();
        if self.current > self.list.len() {
            self.current = self.list.len();
        }
        while let Ok(e) = self.soundaction_receiver.try_recv() {
            e.apply_sound_action(self);
        }
        if self.is_current_download_failed() {
            SoundAction::Next(1).apply_sound_action(self);
        }
        if self.sink.is_finished() {
            if self.is_current_downloaded()
                && self.current().is_some()
                && self.rtcurrent.as_ref() == self.current()
            {
                self.current =
                    advance_after_track_finished(self.current, self.list.len(), self.repeat_mode);
                self.reset_streamed();
                if self.repeat_mode == RepeatMode::One {
                    self.rtcurrent = None;
                }
            }
            self.handle_stream_errors();
            self.update_controls();

            // Skip tracks that failed to download, guarding against an infinite loop in RepeatMode::All.
            let mut skipped = 0usize;
            while self
                .current()
                .map(|x| {
                    self.music_status.get(&x.video_id) == Some(&MusicDownloadStatus::DownloadFailed)
                })
                .unwrap_or(false)
            {
                if self.repeat_mode == RepeatMode::All && !self.list.is_empty() {
                    skipped += 1;
                    if skipped >= self.list.len() {
                        self.current = self.list.len();
                        break;
                    }
                    self.current = (self.current + 1) % self.list.len();
                } else {
                    self.set_relative_current(1);
                }
            }

            // Trigger autoplay radio once per seed track when reaching the end in RepeatMode::Off.
            if self.repeat_mode == RepeatMode::Off
                && self.autoplay_enabled
                && self.current >= self.list.len()
            {
                if let Some(seed) = self.list.last().cloned() {
                    if self.last_radio_seed.as_deref() != Some(seed.video_id.as_str()) {
                        self.last_radio_seed = Some(seed.video_id.clone());
                        crate::tasks::api::spawn_fetch_radio(
                            seed,
                            self.updater.clone(),
                            self.soundaction_sender.clone(),
                            false,
                        );
                    }
                }
            }

            if self.is_current_downloaded() {
                if let Some(video) = self.current().cloned() {
                    let k = CACHE_DIR.join(format!("downloads/{}.mp4", video.video_id));
                    let play_result = if let Some(seek_pos) = self.pending_seek.take() {
                        if !seek_pos.is_zero() {
                            self.sink.play_at(k.as_path(), seek_pos)
                        } else {
                            self.sink.play(k.as_path())
                        }
                    } else {
                        self.sink.play(k.as_path())
                    };
                    match play_result {
                        Ok(()) => {
                            self.rtcurrent = Some(video.clone());
                            self.on_track_started(&video);
                        }
                        Err(PlayError::DecoderError(_)) => {
                            // Cleaning the invalid file
                            DATABASE.remove_video(&video);
                            handle_error(
                                &self.updater,
                                "invalid cleaning MP4",
                                std::fs::remove_file(k),
                            );
                            handle_error(
                                &self.updater,
                                "invalid cleaning JSON",
                                std::fs::remove_file(
                                    CACHE_DIR.join(format!("downloads/{}.json", video.video_id)),
                                ),
                            );
                            self.current = 0;
                            DATABASE.write();
                        }
                        Err(PlayError::Io(ref io_err))
                            if io_err.kind() == std::io::ErrorKind::NotFound =>
                        {
                            // File was evicted or removed from cache: queue for re-download.
                            self.music_status
                                .insert(video.video_id.clone(), MusicDownloadStatus::NotDownloaded);
                            self.last_download_list.clear();
                        }
                        Err(e) => {
                            let _ = self.updater.send(ManagerMessage::PassTo(
                                Screens::DeviceLost,
                                Box::new(ManagerMessage::Error(format!("{e:?}"), Box::new(None))),
                            ));
                        }
                    }
                }
            } else {
                self.try_stream_current();
            }
        } else {
            self.rtcurrent = self.current().cloned();
            if !self.sink.is_paused() && self.last_session_save.elapsed() >= SESSION_SAVE_INTERVAL {
                self.save_session();
                self.last_session_save = Instant::now();
            }
        }
        let to_download = self
            .list
            .iter()
            .skip(self.current)
            .chain(self.list.iter().take(self.current).rev())
            .filter(|x| {
                self.music_status.get(&x.video_id) == Some(&MusicDownloadStatus::NotDownloaded)
            })
            .take(12)
            .cloned()
            .collect::<VecDeque<_>>();
        let new_ids: Vec<String> = to_download.iter().map(|v| v.video_id.clone()).collect();
        if new_ids != self.last_download_list {
            self.last_download_list = new_ids;
            // The song being played is not downloaded yet: fetch it first, alone.
            let current_first = to_download.front().map(|x| &x.video_id)
                == self.list.get(self.current).map(|x| &x.video_id);
            DOWNLOAD_MANAGER.set_download_list(to_download, current_first);
        }

        PLAYER_RUNNING.store(self.current().is_some(), Ordering::SeqCst);
        self.update_status_snapshot();
    }

    /// Plays the current song from its partial download so long songs don't
    /// have to finish downloading first. Only yt-dlp writes a `.part` file.
    fn try_stream_current(&mut self) {
        let Some(video) = self.current().cloned() else {
            return;
        };
        if !matches!(
            self.music_status.get(&video.video_id),
            Some(MusicDownloadStatus::Downloading(_))
        ) || self.streamed.as_ref() == Some(&video.video_id)
        {
            return;
        }
        let downloads = CACHE_DIR.join("downloads");
        let partial = downloads.join(format!("{}.mp4.part", video.video_id));
        let downloaded = std::fs::metadata(&partial).map_or(0, |m| m.len());
        if downloaded < MIN_STREAM_BYTES {
            return;
        }
        self.streamed = Some(video.video_id.clone());
        // The download manager writes the json once the mp4 is complete.
        let json = downloads.join(format!("{}.json", video.video_id));
        let final_path = downloads.join(format!("{}.mp4", video.video_id));
        if let Err(e) =
            self.sink
                .play_streaming(&partial, &final_path, Arc::new(move || json.exists()))
        {
            error!("couldn't stream {}: {e:?}", video.video_id);
        } else {
            self.pending_seek = None;
            self.rtcurrent = Some(video.clone());
            self.on_track_started(&video);
        }
    }

    fn handle_stream_errors(&self) {
        while let Ok(e) = self.stream_error_receiver.try_recv() {
            error!("Stream error: {:?}", e);
            handle_error(&self.updater, "audio device stream error", Err(e));
        }
    }
    fn update_controls(&mut self) {
        let current = self.current().cloned();
        let result = self
            .controls
            .update(current, &self.sink)
            .map_err(|x| format!("{x:?}"));
        handle_error::<String>(&self.updater, "Can't update finished media control", result);
    }
}

pub fn player_system(updater: Sender<ManagerMessage>) -> (Sender<SoundAction>, PlayerState) {
    let (tx, rx) = flume::unbounded::<SoundAction>();
    (tx.clone(), PlayerState::new(tx, rx, updater))
}

#[cfg(test)]
mod tests {
    use common_structs::RepeatMode;
    use ytpapi2::YoutubeMusicVideoRef;

    use super::{
        advance_after_track_finished, build_status_snapshot, compute_playback_state,
        StatusSnapshotParams,
    };

    fn sample_video(id: &str) -> YoutubeMusicVideoRef {
        YoutubeMusicVideoRef {
            title: format!("Title {id}"),
            author: format!("Artist {id}"),
            album: format!("Album {id}"),
            video_id: id.to_string(),
            duration: "3:30".to_string(),
        }
    }

    #[test]
    fn repeat_mode_transitions_after_track_finished() {
        // Empty queue always returns 0
        assert_eq!(advance_after_track_finished(0, 0, RepeatMode::Off), 0);
        assert_eq!(advance_after_track_finished(0, 0, RepeatMode::All), 0);
        assert_eq!(advance_after_track_finished(0, 0, RepeatMode::One), 0);

        // RepeatMode::One stays on the same track
        assert_eq!(advance_after_track_finished(0, 3, RepeatMode::One), 0);
        assert_eq!(advance_after_track_finished(2, 3, RepeatMode::One), 2);

        // RepeatMode::All wraps from last track back to 0
        assert_eq!(advance_after_track_finished(0, 3, RepeatMode::All), 1);
        assert_eq!(advance_after_track_finished(1, 3, RepeatMode::All), 2);
        assert_eq!(advance_after_track_finished(2, 3, RepeatMode::All), 0);
        assert_eq!(advance_after_track_finished(0, 1, RepeatMode::All), 0);

        // RepeatMode::Off advances and stops at list_len
        assert_eq!(advance_after_track_finished(0, 3, RepeatMode::Off), 1);
        assert_eq!(advance_after_track_finished(2, 3, RepeatMode::Off), 3);
        assert_eq!(advance_after_track_finished(3, 3, RepeatMode::Off), 3);
    }

    #[test]
    fn playback_state_classification_covers_all_four_states() {
        assert_eq!(compute_playback_state(false, false, false), "playing");
        assert_eq!(compute_playback_state(false, false, true), "playing");
        assert_eq!(compute_playback_state(false, true, false), "paused");
        assert_eq!(compute_playback_state(true, false, true), "buffering");
        assert_eq!(compute_playback_state(true, true, true), "buffering");
        assert_eq!(compute_playback_state(true, false, false), "stopped");
        assert_eq!(compute_playback_state(true, true, false), "stopped");
    }

    #[test]
    fn build_status_snapshot_populates_metadata_and_flags() {
        let track = sample_video("vid42");
        let playing = build_status_snapshot(StatusSnapshotParams {
            is_finished: false,
            is_paused: false,
            is_buffering: false,
            current_track: Some(&track),
            elapsed_secs: 83,
            duration_secs: 210,
            volume: 65,
            muted: true,
            shuffle: true,
            repeat_mode: RepeatMode::All,
            autoplay: true,
            queue_index: 2,
            queue_len: 10,
            audio_device: Some("USB DAC".to_string()),
        });
        assert_eq!(playing.state, "playing");
        assert_eq!(playing.title.as_deref(), Some("Title vid42"));
        assert_eq!(playing.author.as_deref(), Some("Artist vid42"));
        assert_eq!(playing.album.as_deref(), Some("Album vid42"));
        assert_eq!(playing.video_id.as_deref(), Some("vid42"));
        assert_eq!(playing.elapsed_secs, 83);
        assert_eq!(playing.duration_secs, 210);
        assert_eq!(playing.volume, 65);
        assert!(playing.muted);
        assert!(playing.shuffle);
        assert_eq!(playing.repeat, "all");
        assert!(playing.autoplay);
        assert_eq!(playing.queue_index, 2);
        assert_eq!(playing.queue_len, 10);
        assert_eq!(playing.audio_device.as_deref(), Some("USB DAC"));

        // When finished & buffering, elapsed_secs resets to 0
        let buffering = build_status_snapshot(StatusSnapshotParams {
            is_finished: true,
            is_paused: false,
            is_buffering: true,
            current_track: Some(&track),
            elapsed_secs: 99,
            duration_secs: 0,
            volume: 50,
            muted: false,
            shuffle: false,
            repeat_mode: RepeatMode::One,
            autoplay: false,
            queue_index: 0,
            queue_len: 1,
            audio_device: None,
        });
        assert_eq!(buffering.state, "buffering");
        assert_eq!(buffering.elapsed_secs, 0);
        assert_eq!(buffering.repeat, "one");

        // When stopped with no track
        let stopped = build_status_snapshot(StatusSnapshotParams {
            is_finished: true,
            is_paused: false,
            is_buffering: false,
            current_track: None,
            elapsed_secs: 10,
            duration_secs: 0,
            volume: 50,
            muted: false,
            shuffle: false,
            repeat_mode: RepeatMode::Off,
            autoplay: false,
            queue_index: 0,
            queue_len: 0,
            audio_device: None,
        });
        assert_eq!(stopped.state, "stopped");
        assert_eq!(stopped.title, None);
        assert_eq!(stopped.video_id, None);
        assert_eq!(stopped.elapsed_secs, 0);
        assert_eq!(stopped.repeat, "off");
    }
}
