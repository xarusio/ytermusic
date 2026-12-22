use common_structs::{MusicDownloadStatus, RepeatMode};
use download_manager::{DownloadManagerMessage, MessageHandler};
use flume::Sender;
use log::{error, trace, warn};
use rand::seq::SliceRandom;
use std::{collections::HashSet, fs, path::Path, sync::Arc, time::Duration};
use ytpapi2::YoutubeMusicVideoRef;

use crate::{
    consts::{CACHE_DIR, CONFIG},
    errors::handle_error_option,
    systems::{player::PlayerState, DOWNLOAD_MANAGER},
    ShutdownSignal, DATABASE,
};

/// Actions that can be sent to the player from other services
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum SoundAction {
    /// Set the volume of the player to the given value
    SetVolume(f32),
    Cleanup,
    PlayPause,
    Play,
    Pause,
    RestartPlayer,
    Plus,
    Minus,
    /// Seek to a specific time in the current song in seconds
    SeekTo(Duration),
    Previous(usize),
    Forward,
    Backward,
    Next(usize),
    AddVideosToQueue(Vec<YoutubeMusicVideoRef>),
    AddVideoUnary(YoutubeMusicVideoRef),
    DeleteVideoUnary,
    ReplaceQueue(Vec<YoutubeMusicVideoRef>),
    VideoStatusUpdate(String, MusicDownloadStatus),
    ToggleMute,
    ToggleShuffle,
    CycleRepeat,
    ToggleAutoplay,
    RemoveFromQueue,
    DeleteFromCache(YoutubeMusicVideoRef),
    MoveQueueItem(isize),
    PlayNext(YoutubeMusicVideoRef),
    AppendToQueue(YoutubeMusicVideoRef),
    PlayNow(YoutubeMusicVideoRef),
    PlayPlaylistAt {
        name: String,
        videos: Vec<YoutubeMusicVideoRef>,
        start_index: usize,
        seek_secs: Option<u64>,
    },
    RestoreSession(database::SessionState),
    SwitchAudioDevice(Option<String>),
    AppendRadioTracks(Vec<YoutubeMusicVideoRef>),
    SetTrackLike(String, ytpapi2::LikeStatus),
    SaveSession,
}

/// Non-destructive shuffle toggle helper.
///
/// - When enabling shuffle: saves the current queue into `unshuffled_list`, pins the active
///   track at index `0` (so playback continues uninterrupted), and shuffles all other tracks.
/// - When disabling shuffle: restores `unshuffled_list` (keeping any tracks appended while
///   shuffled) and locates the active track's restored index without interrupting playback.
pub(crate) fn toggle_shuffle_queue<R: rand::Rng + ?Sized>(
    list: &mut Vec<YoutubeMusicVideoRef>,
    unshuffled_list: &mut Option<Vec<YoutubeMusicVideoRef>>,
    current: usize,
    shuffle_enabled: bool,
    rng: &mut R,
) -> (bool, usize) {
    if list.is_empty() {
        if shuffle_enabled {
            *unshuffled_list = None;
        }
        return (!shuffle_enabled, 0);
    }

    if !shuffle_enabled {
        *unshuffled_list = Some(list.clone());
        if current < list.len() {
            let active = list.remove(current);
            list.shuffle(rng);
            list.insert(0, active);
            (true, 0)
        } else {
            list.shuffle(rng);
            (true, current.min(list.len()))
        }
    } else {
        let current_id = list.get(current).map(|v| v.video_id.clone());
        if let Some(mut restored) = unshuffled_list.take() {
            // Preserve any tracks added while shuffle was active that weren't in the snapshot.
            let known: HashSet<String> = restored.iter().map(|v| v.video_id.clone()).collect();
            for item in list.iter() {
                if !known.contains(&item.video_id) {
                    restored.push(item.clone());
                }
            }
            let new_current = if current >= list.len() {
                restored.len()
            } else {
                current_id
                    .as_deref()
                    .and_then(|id| restored.iter().position(|v| v.video_id == id))
                    .unwrap_or_else(|| current.min(restored.len().saturating_sub(1)))
            };
            *list = restored;
            (false, new_current)
        } else {
            (false, current.min(list.len()))
        }
    }
}

/// Removes the track at `idx` from `list` (and a single matching entry from `unshuffled_list`)
/// without touching on-disk cache files.
///
/// Returns `(removed_track, removed_was_current)` if `idx` was valid.
pub(crate) fn remove_queue_index(
    list: &mut Vec<YoutubeMusicVideoRef>,
    unshuffled_list: &mut Option<Vec<YoutubeMusicVideoRef>>,
    current: &mut usize,
    idx: usize,
) -> Option<(YoutubeMusicVideoRef, bool)> {
    if idx >= list.len() {
        return None;
    }
    let removed = list.remove(idx);
    if let Some(unshuffled) = unshuffled_list.as_mut() {
        if let Some(pos) = unshuffled
            .iter()
            .position(|v| v.video_id == removed.video_id)
        {
            unshuffled.remove(pos);
        }
    }
    let removed_was_current = idx == *current;
    if idx < *current {
        *current -= 1;
    }
    Some((removed, removed_was_current))
}

/// Removes all occurrences of `video_id` from `list` and `unshuffled_list` and deletes its
/// cached `.json`, `.mp4`, and `.mp4.part` files under `cache_dir/downloads`.
///
/// Returns `true` if the currently playing track was removed.
pub(crate) fn delete_track_from_cache_and_queue(
    cache_dir: &Path,
    list: &mut Vec<YoutubeMusicVideoRef>,
    unshuffled_list: &mut Option<Vec<YoutubeMusicVideoRef>>,
    current: &mut usize,
    video_id: &str,
) -> bool {
    let removed_current = list
        .get(*current)
        .is_some_and(|cur| cur.video_id == video_id);
    let removed_before_current = list
        .iter()
        .take((*current).min(list.len()))
        .filter(|v| v.video_id == video_id)
        .count();

    list.retain(|v| v.video_id != video_id);
    if let Some(unshuffled) = unshuffled_list.as_mut() {
        unshuffled.retain(|v| v.video_id != video_id);
    }
    *current = (*current).saturating_sub(removed_before_current);

    let downloads_dir = cache_dir.join("downloads");
    for suffix in ["json", "mp4", "mp4.part"] {
        let path = downloads_dir.join(format!("{video_id}.{suffix}"));
        match fs::remove_file(&path) {
            Ok(()) => trace!("Deleted cached file {:?}", path),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => error!("Error deleting cached file {:?}: {err}", path),
        }
    }

    removed_current
}

/// Moves the track at `from_idx` by `delta` positions (clamped to `0..list.len()`), keeping
/// `*current` pointing to the same track throughout. Returns the new index if a move occurred.
pub(crate) fn move_queue_item(
    list: &mut [YoutubeMusicVideoRef],
    current: &mut usize,
    from_idx: usize,
    delta: isize,
) -> Option<usize> {
    if list.len() < 2 || from_idx >= list.len() || delta == 0 {
        return None;
    }
    let max_idx = list.len() - 1;
    let to_idx = from_idx.saturating_add_signed(delta).min(max_idx);
    if to_idx == from_idx {
        return None;
    }

    if from_idx < to_idx {
        list[from_idx..=to_idx].rotate_left(1);
        if *current == from_idx {
            *current = to_idx;
        } else if *current > from_idx && *current <= to_idx {
            *current -= 1;
        }
    } else {
        list[to_idx..=from_idx].rotate_right(1);
        if *current == from_idx {
            *current = to_idx;
        } else if *current >= to_idx && *current < from_idx {
            *current += 1;
        }
    }

    Some(to_idx)
}

impl SoundAction {
    fn insert(player: &mut PlayerState, video: String, status: MusicDownloadStatus) {
        if matches!(
            player.music_status.get(&video),
            Some(&MusicDownloadStatus::DownloadFailed)
        ) {
            DOWNLOAD_MANAGER.remove_from_in_downloads(&video);
        }
        if matches!(
            player.music_status.get(&video),
            Some(&MusicDownloadStatus::Downloading(_) | &MusicDownloadStatus::Downloaded)
        ) && status == MusicDownloadStatus::NotDownloaded
        {
            return;
        }
        player.music_status.insert(video, status);
    }

    fn register_video_status(player: &mut PlayerState, video: &YoutubeMusicVideoRef) {
        let is_downloaded = DATABASE.read().iter().any(|e| e.video_id == video.video_id);
        let status = if is_downloaded {
            MusicDownloadStatus::Downloaded
        } else {
            MusicDownloadStatus::NotDownloaded
        };
        Self::insert(player, video.video_id.clone(), status);
    }

    fn clear_queue_and_downloads(player: &mut PlayerState) {
        player.list.clear();
        player.unshuffled_list = None;
        player.current = 0;
        player.rtcurrent = None;
        player.music_status.clear();
        player.reset_streamed();
        player.reset_radio_seed();
        player.pending_seek = None;
        player.last_download_list.clear();
        player.sink.stop();
        DOWNLOAD_MANAGER.clean(
            ShutdownSignal,
            download_manager_handler(player.soundaction_sender.clone()),
        );
    }

    pub fn apply_sound_action(self, player: &mut PlayerState) {
        match self {
            Self::SetVolume(volume) => {
                player.sink.set_volume((volume * 100.0).round() as i32);
            }
            Self::SeekTo(time) => player.sink.seek_to(time),
            Self::Backward => player.sink.seek_bw(),
            Self::Forward => player.sink.seek_fw(),
            Self::PlayPause => {
                player.sink.toggle_playback();
                if player.sink.is_paused() {
                    player.save_session();
                }
            }
            Self::Play => player.sink.resume(),
            Self::Pause => {
                player.sink.pause();
                player.save_session();
            }
            Self::Cleanup => {
                player.list.clear();
                player.unshuffled_list = None;
                player.current = 0;
                player.rtcurrent = None;
                player.playlist_name = None;
                player.music_status.clear();
                player.reset_streamed();
                player.reset_radio_seed();
                player.pending_seek = None;
                player.last_download_list.clear();
                player.sink.stop();
                player.list_selector.update(0, 0);
            }
            Self::Plus => player.sink.volume_up(),
            Self::Minus => player.sink.volume_down(),
            Self::Next(a) => {
                player.sink.stop();
                player.reset_streamed();
                player.pending_seek = None;
                if player.repeat_mode == RepeatMode::All && a > 0 && !player.list.is_empty() {
                    player.current = (player.current + a) % player.list.len();
                } else {
                    player.set_relative_current(a as _);
                }
            }
            Self::VideoStatusUpdate(video, status) => {
                player.music_status.insert(video, status);
            }
            Self::AddVideosToQueue(video) => {
                let db = DATABASE.read();
                for v in video {
                    Self::insert(
                        player,
                        v.video_id.clone(),
                        if db.iter().any(|e| e.video_id == v.video_id) {
                            MusicDownloadStatus::Downloaded
                        } else {
                            MusicDownloadStatus::NotDownloaded
                        },
                    );
                    if let Some(unshuffled) = player.unshuffled_list.as_mut() {
                        unshuffled.push(v.clone());
                    }
                    player.list.push(v);
                }
            }
            Self::Previous(a) => {
                player.pending_seek = None;
                if player.repeat_mode == RepeatMode::All
                    && a > 0
                    && !player.list.is_empty()
                    && player.current < a
                {
                    let len = player.list.len();
                    player.current = (len + player.current - (a % len)) % len;
                } else {
                    player.set_relative_current(-(a as isize));
                }
                player.reset_streamed();
                player.sink.stop();
            }
            Self::RestartPlayer => {
                if let Some(new_sink) =
                    handle_error_option(&player.updater, "update player", player.sink.update())
                {
                    player.sink = new_sink;
                    if let Some(e) = player.current().cloned() {
                        Self::AddVideoUnary(e).apply_sound_action(player);
                    }
                }
            }
            Self::AddVideoUnary(video) => {
                Self::register_video_status(player, &video);
                if player.list.is_empty() {
                    player.list.push(video);
                } else {
                    let insert_pos = (player.current + 1).min(player.list.len());
                    player.list.insert(insert_pos, video);
                }
            }
            Self::DeleteVideoUnary | Self::RemoveFromQueue => {
                let idx = player.list_selector.scroll_position();
                let Some((removed, removed_current)) = remove_queue_index(
                    &mut player.list,
                    &mut player.unshuffled_list,
                    &mut player.current,
                    idx,
                ) else {
                    return;
                };
                if removed_current {
                    player.sink.stop();
                    player.reset_streamed();
                    player.rtcurrent = None;
                    player.pending_seek = None;
                }
                player
                    .list_selector
                    .update(player.list.len(), player.current);
                if !player.list.is_empty() && !removed_current {
                    player
                        .list_selector
                        .scroll_to(idx.min(player.list.len() - 1));
                }
                player.send_toast(format!("Removed '{}' from queue", removed.title));
                player.save_session();
            }
            Self::DeleteFromCache(video) => {
                DOWNLOAD_MANAGER.remove_from_in_downloads(&video.video_id);
                player.music_status.remove(&video.video_id);
                let removed_current = delete_track_from_cache_and_queue(
                    &CACHE_DIR,
                    &mut player.list,
                    &mut player.unshuffled_list,
                    &mut player.current,
                    &video.video_id,
                );
                if removed_current {
                    player.sink.stop();
                    player.reset_streamed();
                    player.rtcurrent = None;
                    player.pending_seek = None;
                }
                DATABASE.remove_video(&video);
                player
                    .list_selector
                    .update(player.list.len(), player.current);
                player.send_toast(format!("Deleted '{}' from cache", video.title));
                player.save_session();
            }
            Self::ReplaceQueue(videos) => {
                player
                    .list
                    .truncate((player.current + 1).min(player.list.len()));
                player.unshuffled_list = None;
                player.shuffle_enabled = false;
                player.pending_seek = None;
                player.reset_streamed();
                player.reset_radio_seed();
                player.last_download_list.clear();
                DOWNLOAD_MANAGER.clean(
                    ShutdownSignal,
                    download_manager_handler(player.soundaction_sender.clone()),
                );
                Self::AddVideosToQueue(videos).apply_sound_action(player);
                Self::Next(1).apply_sound_action(player);
            }
            Self::ToggleMute => {
                let muted = player.sink.toggle_mute();
                player.send_toast(if muted { "Muted" } else { "Unmuted" });
                player.save_session();
            }
            Self::ToggleShuffle => {
                let mut rng = rand::thread_rng();
                let (new_shuffle, new_current) = toggle_shuffle_queue(
                    &mut player.list,
                    &mut player.unshuffled_list,
                    player.current,
                    player.shuffle_enabled,
                    &mut rng,
                );
                player.shuffle_enabled = new_shuffle;
                player.current = new_current;
                if !player.sink.is_finished() {
                    player.rtcurrent = player.current().cloned();
                }
                player
                    .list_selector
                    .update(player.list.len(), player.current);
                player.send_toast(if new_shuffle {
                    "Shuffle: ON"
                } else {
                    "Shuffle: OFF"
                });
                player.save_session();
            }
            Self::CycleRepeat => {
                player.repeat_mode = player.repeat_mode.next();
                player.send_toast(format!("Repeat: {}", player.repeat_mode.display_name()));
                player.save_session();
            }
            Self::ToggleAutoplay => {
                player.autoplay_enabled = !player.autoplay_enabled;
                if player.autoplay_enabled {
                    player.reset_radio_seed();
                }
                player.send_toast(format!(
                    "Autoplay radio: {}",
                    if player.autoplay_enabled { "ON" } else { "OFF" }
                ));
                player.save_session();
            }
            Self::MoveQueueItem(delta) => {
                let from_idx = player.list_selector.scroll_position();
                if let Some(new_idx) =
                    move_queue_item(&mut player.list, &mut player.current, from_idx, delta)
                {
                    player
                        .list_selector
                        .update(player.list.len(), player.current);
                    player.list_selector.scroll_to(new_idx);
                    player.save_session();
                }
            }
            Self::PlayNext(video) => {
                let title = video.title.clone();
                Self::register_video_status(player, &video);
                if let Some(unshuffled) = player.unshuffled_list.as_mut() {
                    unshuffled.push(video.clone());
                }
                if player.list.is_empty() {
                    player.list.push(video);
                    player.current = 0;
                } else {
                    let insert_pos = (player.current + 1).min(player.list.len());
                    player.list.insert(insert_pos, video);
                }
                player
                    .list_selector
                    .update(player.list.len(), player.current);
                player.send_toast(format!("Queued next: {title}"));
                player.save_session();
            }
            Self::AppendToQueue(video) => {
                let title = video.title.clone();
                Self::register_video_status(player, &video);
                if let Some(unshuffled) = player.unshuffled_list.as_mut() {
                    unshuffled.push(video.clone());
                }
                player.list.push(video);
                player
                    .list_selector
                    .update(player.list.len(), player.current);
                player.send_toast(format!("Added to queue: {title}"));
                player.save_session();
            }
            Self::PlayNow(video) => {
                Self::register_video_status(player, &video);
                if let Some(unshuffled) = player.unshuffled_list.as_mut() {
                    unshuffled.push(video.clone());
                }
                if player.list.is_empty() {
                    player.list.push(video);
                    player.current = 0;
                } else {
                    let insert_pos = (player.current + 1).min(player.list.len());
                    player.list.insert(insert_pos, video);
                    player.current = insert_pos;
                }
                player.sink.stop();
                player.reset_streamed();
                player.rtcurrent = None;
                player.pending_seek = None;
                player.reset_radio_seed();
                player.last_download_list.clear();
                player
                    .list_selector
                    .update(player.list.len(), player.current);
                player.list_selector.scroll_to(player.current);
                player.save_session();
            }
            Self::PlayPlaylistAt {
                name,
                videos,
                start_index,
                seek_secs,
            } => {
                if name != "Local musics" && !videos.is_empty() {
                    if let Ok(serialized) = serde_json::to_string(&(&name, &videos)) {
                        if let Err(err) =
                            fs::write(CACHE_DIR.join("last-playlist.json"), serialized)
                        {
                            warn!("Failed to write last-playlist.json: {err}");
                        }
                    }
                }
                Self::clear_queue_and_downloads(player);
                Self::AddVideosToQueue(videos).apply_sound_action(player);
                player.playlist_name = Some(name);
                player.current = start_index.min(player.list.len().saturating_sub(1));
                player.pending_seek = seek_secs.filter(|&s| s > 0).map(Duration::from_secs);

                if CONFIG.player.shuffle
                    && start_index == 0
                    && seek_secs.is_none()
                    && !player.list.is_empty()
                {
                    player.unshuffled_list = Some(player.list.clone());
                    player.list.shuffle(&mut rand::thread_rng());
                    player.shuffle_enabled = true;
                    player.current = 0;
                } else {
                    player.shuffle_enabled = false;
                    player.unshuffled_list = None;
                }

                player
                    .list_selector
                    .update(player.list.len(), player.current);
                player.list_selector.scroll_to(player.current);
                player.save_session();
            }
            Self::RestoreSession(session) => {
                Self::clear_queue_and_downloads(player);

                // Restore volume before mute so positive volume does not auto-unmute a muted session.
                player.sink.set_volume(i32::from(session.volume));
                player.sink.set_muted(session.muted);
                player.repeat_mode = RepeatMode::from_str_lossy(&session.repeat_mode);
                player.autoplay_enabled = session.autoplay;
                player.shuffle_enabled = session.shuffle;

                if let Some(ref device_name) = session.audio_device {
                    if let Err(err) = player.sink.switch_device(Some(device_name.as_str())) {
                        warn!("Could not restore saved audio device '{device_name}': {err:?}");
                    }
                }

                Self::AddVideosToQueue(session.queue).apply_sound_action(player);
                player.playlist_name = session.playlist_name;
                player.current = session
                    .current_index
                    .min(player.list.len().saturating_sub(1));
                player.pending_seek =
                    (session.elapsed_secs > 0).then(|| Duration::from_secs(session.elapsed_secs));
                player
                    .list_selector
                    .update(player.list.len(), player.current);
                player.list_selector.scroll_to(player.current);
            }
            Self::SwitchAudioDevice(device_name) => {
                match player.sink.switch_device(device_name.as_deref()) {
                    Ok(()) => {
                        let label = device_name.as_deref().unwrap_or("System Default");
                        player.send_toast(format!("Audio output: {label}"));
                        player.save_session();
                    }
                    Err(e) => {
                        error!("Audio switch failed: {e:?}");
                        player.send_toast(format!("Audio switch failed: {e:?}"));
                    }
                }
            }
            Self::AppendRadioTracks(tracks) => {
                let existing: HashSet<String> =
                    player.list.iter().map(|v| v.video_id.clone()).collect();
                let mut seen_new: HashSet<String> = HashSet::new();
                let mut added_count = 0usize;
                let db = DATABASE.read();
                for v in tracks {
                    if existing.contains(&v.video_id) || !seen_new.insert(v.video_id.clone()) {
                        continue;
                    }
                    let status = if db.iter().any(|e| e.video_id == v.video_id) {
                        MusicDownloadStatus::Downloaded
                    } else {
                        MusicDownloadStatus::NotDownloaded
                    };
                    Self::insert(player, v.video_id.clone(), status);
                    if let Some(unshuffled) = player.unshuffled_list.as_mut() {
                        unshuffled.push(v.clone());
                    }
                    player.list.push(v);
                    added_count += 1;
                }
                drop(db);
                if added_count > 0 {
                    player
                        .list_selector
                        .update(player.list.len(), player.current);
                    player.send_toast(format!(
                        "Added {added_count} radio track{}",
                        if added_count == 1 { "" } else { "s" }
                    ));
                    player.save_session();
                }
            }
            Self::SetTrackLike(video_id, status) => {
                player.liked_status.insert(video_id, status);
            }
            Self::SaveSession => {
                player.save_session();
            }
        }
    }
}

pub fn download_manager_handler(sender: Sender<SoundAction>) -> MessageHandler {
    Arc::new(move |message| match message {
        DownloadManagerMessage::VideoStatusUpdate(video, status) => {
            let _ = sender.send(SoundAction::VideoStatusUpdate(video, status));
        }
    })
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashSet,
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    use rand::{rngs::StdRng, SeedableRng};
    use ytpapi2::YoutubeMusicVideoRef;

    use super::{
        delete_track_from_cache_and_queue, move_queue_item, remove_queue_index,
        toggle_shuffle_queue,
    };

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ytermusic_sound_action_{prefix}_{}_{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp test dir");
            Self(dir)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn video(id: &str) -> YoutubeMusicVideoRef {
        YoutubeMusicVideoRef {
            title: format!("Song {id}"),
            author: format!("Artist {id}"),
            album: format!("Album {id}"),
            video_id: id.to_string(),
            duration: "3:00".to_string(),
        }
    }

    fn ids(list: &[YoutubeMusicVideoRef]) -> Vec<&str> {
        list.iter().map(|v| v.video_id.as_str()).collect()
    }

    #[test]
    fn non_destructive_shuffle_pins_current_track_and_restores_original_order() {
        let original = vec![video("a"), video("b"), video("c"), video("d"), video("e")];
        let mut list = original.clone();
        let mut unshuffled = None;
        let mut rng = StdRng::seed_from_u64(42);

        // Current track is "c" (index 2). Enabling shuffle keeps "c" at index 0.
        let (shuffle_on, current_after_on) =
            toggle_shuffle_queue(&mut list, &mut unshuffled, 2, false, &mut rng);
        assert!(shuffle_on);
        assert_eq!(current_after_on, 0);
        assert_eq!(list[0].video_id, "c");
        assert_eq!(
            unshuffled.as_ref().map(|u| ids(u)),
            Some(vec!["a", "b", "c", "d", "e"])
        );
        // All 5 unique items remain present.
        let shuffled_set: HashSet<&str> = list.iter().map(|v| v.video_id.as_str()).collect();
        assert_eq!(shuffled_set.len(), 5);

        // User advances to index 3 while shuffled, then disables shuffle.
        let playing_id = list[3].video_id.clone();
        let (shuffle_off, current_after_off) =
            toggle_shuffle_queue(&mut list, &mut unshuffled, 3, true, &mut rng);
        assert!(!shuffle_off);
        assert!(unshuffled.is_none());
        assert_eq!(ids(&list), vec!["a", "b", "c", "d", "e"]);
        assert_eq!(list[current_after_off].video_id, playing_id);
    }

    #[test]
    fn non_destructive_shuffle_handles_empty_queue() {
        let mut list = Vec::new();
        let mut unshuffled = None;
        let mut rng = StdRng::seed_from_u64(7);

        let (on, cur) = toggle_shuffle_queue(&mut list, &mut unshuffled, 0, false, &mut rng);
        assert!(on);
        assert_eq!(cur, 0);

        let (off, cur) = toggle_shuffle_queue(&mut list, &mut unshuffled, 0, true, &mut rng);
        assert!(!off);
        assert_eq!(cur, 0);
    }

    #[test]
    fn move_queue_item_reorders_and_tracks_current_index() {
        let mut list = vec![video("a"), video("b"), video("c"), video("d")];
        let mut current = 1; // "b"

        // Move "b" (current) down by 1 -> index 2
        assert_eq!(move_queue_item(&mut list, &mut current, 1, 1), Some(2));
        assert_eq!(ids(&list), vec!["a", "c", "b", "d"]);
        assert_eq!(current, 2);

        // Move "d" (index 3) up by 1 -> swaps with current "b" (index 2)
        assert_eq!(move_queue_item(&mut list, &mut current, 3, -1), Some(2));
        assert_eq!(ids(&list), vec!["a", "c", "d", "b"]);
        assert_eq!(current, 3);

        // Boundary clamps return None
        assert_eq!(move_queue_item(&mut list, &mut current, 0, -1), None);
        assert_eq!(move_queue_item(&mut list, &mut current, 3, 1), None);
        assert_eq!(ids(&list), vec!["a", "c", "d", "b"]);
        assert_eq!(current, 3);

        // Move "d" up by 2 -> index 0, current "b" stays at 3
        assert_eq!(move_queue_item(&mut list, &mut current, 2, -2), Some(0));
        assert_eq!(ids(&list), vec!["d", "a", "c", "b"]);
        assert_eq!(current, 3);
    }

    #[test]
    fn remove_from_queue_is_non_destructive_and_adjusts_current() {
        let tmp = TempDirGuard::new("remove_queue");
        let downloads = tmp.0.join("downloads");
        fs::create_dir_all(&downloads).unwrap();
        let mp4_path = downloads.join("a.mp4");
        let json_path = downloads.join("a.json");
        fs::write(&mp4_path, b"audio").unwrap();
        fs::write(&json_path, b"{}").unwrap();

        let mut list = vec![video("a"), video("b"), video("c")];
        let mut unshuffled = Some(list.clone());
        let mut current = 1; // "b"

        // Remove item before current ("a")
        let res = remove_queue_index(&mut list, &mut unshuffled, &mut current, 0);
        assert_eq!(
            res.as_ref()
                .map(|(v, was_cur)| (v.video_id.as_str(), *was_cur)),
            Some(("a", false))
        );
        assert_eq!(ids(&list), vec!["b", "c"]);
        assert_eq!(unshuffled.as_ref().map(|u| ids(u)), Some(vec!["b", "c"]));
        assert_eq!(current, 0);
        // Cached files must remain intact on disk!
        assert!(mp4_path.exists());
        assert!(json_path.exists());

        // Remove current item ("b")
        let res = remove_queue_index(&mut list, &mut unshuffled, &mut current, 0);
        assert_eq!(
            res.as_ref()
                .map(|(v, was_cur)| (v.video_id.as_str(), *was_cur)),
            Some(("b", true))
        );
        assert_eq!(ids(&list), vec!["c"]);
        assert_eq!(current, 0);

        // Out-of-bounds removal is a safe no-op
        assert!(remove_queue_index(&mut list, &mut unshuffled, &mut current, 5).is_none());
    }

    #[test]
    fn delete_from_cache_removes_files_and_queue_entries() {
        let tmp = TempDirGuard::new("delete_cache");
        let downloads = tmp.0.join("downloads");
        fs::create_dir_all(&downloads).unwrap();
        let mp4_b = downloads.join("b.mp4");
        let json_b = downloads.join("b.json");
        let part_b = downloads.join("b.mp4.part");
        let mp4_c = downloads.join("c.mp4");
        fs::write(&mp4_b, b"audio-b").unwrap();
        fs::write(&json_b, b"{}").unwrap();
        fs::write(&part_b, b"part-b").unwrap();
        fs::write(&mp4_c, b"audio-c").unwrap();

        let mut list = vec![video("a"), video("b"), video("c"), video("b")];
        let mut unshuffled = Some(vec![video("a"), video("b"), video("c")]);
        let mut current = 2; // "c"

        let removed_current = delete_track_from_cache_and_queue(
            &tmp.0,
            &mut list,
            &mut unshuffled,
            &mut current,
            "b",
        );
        assert!(!removed_current);
        assert_eq!(ids(&list), vec!["a", "c"]);
        assert_eq!(unshuffled.as_ref().map(|u| ids(u)), Some(vec!["a", "c"]));
        assert_eq!(current, 1); // still pointing at "c"
        assert!(!mp4_b.exists());
        assert!(!json_b.exists());
        assert!(!part_b.exists());
        assert!(mp4_c.exists());

        // Deleting currently playing track "c" reports removed_current == true
        let removed_current = delete_track_from_cache_and_queue(
            &tmp.0,
            &mut list,
            &mut unshuffled,
            &mut current,
            "c",
        );
        assert!(removed_current);
        assert_eq!(ids(&list), vec!["a"]);
        assert!(!mp4_c.exists());
    }
}
