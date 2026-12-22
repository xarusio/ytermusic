use std::sync::{Arc, Mutex, OnceLock, RwLock};

use flume::Sender;
use log::{error, info};
use once_cell::sync::Lazy;
use tokio::{sync::Semaphore, task::JoinSet};
use ytpapi2::{
    Endpoint, HeaderMap, HeaderValue, LikeStatus, YoutubeMusicInstance, YoutubeMusicPlaylistRef,
    YoutubeMusicVideoRef, YT_USER_AGENT,
};

use crate::{
    auth,
    consts::CONFIG,
    run_service,
    structures::{performance, sound_action::SoundAction},
    term::{ManagerMessage, Screens},
    try_get_cookies,
};

/// Shared API client, set once the API task has connected.
/// Prefer [`current_api`] so callers also see refreshed sessions after in-app relogin.
#[allow(dead_code)]
pub static API: OnceLock<Arc<YoutubeMusicInstance>> = OnceLock::new();

/// Latest active API client; supports replacing or clearing the client across
/// auth expiry and in-app reconnects.
static CURRENT_API: Lazy<RwLock<Option<Arc<YoutubeMusicInstance>>>> =
    Lazy::new(|| RwLock::new(None));

/// Limits how many playlists are fetched at once, each response is parsed fully in memory.
pub static FETCH_LIMIT: Lazy<Semaphore> = Lazy::new(|| Semaphore::new(CONFIG.global.fetch_limit()));

/// User-editable playlists collected from library endpoints (deduplicated by playlist ID).
pub static EDITABLE_PLAYLISTS: Lazy<RwLock<Vec<YoutubeMusicPlaylistRef>>> =
    Lazy::new(|| RwLock::new(Vec::new()));

const OFFLINE_TOAST: &str = "Offline: connect to YouTube Music first";

/// Returns the currently active YouTube Music API client, or `None` when offline
/// or awaiting re-authentication.
pub fn current_api() -> Option<Arc<YoutubeMusicInstance>> {
    CURRENT_API.read().ok().and_then(|guard| guard.clone())
}

fn clear_current_api() {
    if let Ok(mut current) = CURRENT_API.write() {
        *current = None;
    }
}

fn insert_editable_playlist(
    list: &mut Vec<YoutubeMusicPlaylistRef>,
    playlist: &YoutubeMusicPlaylistRef,
) {
    if !ytpapi2::is_editable_playlist_id(&playlist.browse_id) {
        return;
    }
    let normalized = ytpapi2::normalize_playlist_id(&playlist.browse_id);
    if !list
        .iter()
        .any(|existing| ytpapi2::normalize_playlist_id(&existing.browse_id) == normalized)
    {
        list.push(playlist.clone());
    }
}

fn record_editable_playlist(playlist: &YoutubeMusicPlaylistRef) {
    if let Ok(mut guard) = EDITABLE_PLAYLISTS.write() {
        insert_editable_playlist(&mut guard, playlist);
    }
}

async fn create_instance() -> ytpapi2::Result<YoutubeMusicInstance> {
    if let Some(cookies) = try_get_cookies() {
        let mut headermap = HeaderMap::new();
        let cookie_val = HeaderValue::from_str(&cookies)
            .map_err(|_| ytpapi2::YoutubeMusicError::InvalidHeaders)?;
        headermap.insert("cookie", cookie_val);
        headermap.insert("user-agent", HeaderValue::from_static(YT_USER_AGENT));
        YoutubeMusicInstance::new(headermap, auth::read_account_id()).await
    } else {
        YoutubeMusicInstance::from_header_file(auth::headers_file_path().as_path()).await
    }
}

pub fn get_text_cookies_expired_or_invalid() -> String {
    let path = auth::headers_file_path();
    format!(
        "Authentication failed (cookies expired, missing, or invalid).\nRun `ytermusic --login` (or `ytermusic --with-auto-cookies`) to refresh `{}`.",
        path.display()
    )
}

pub fn spawn_api_task(updater_s: Sender<ManagerMessage>) {
    run_service(async move {
        info!("API task on");
        let guard = performance::guard("API task");
        let _ = updater_s.send(ManagerMessage::SetApiStatus(
            "Fetching playlists...".to_string(),
        ));
        let client = create_instance().await;
        match client {
            Ok(api) => {
                let api = Arc::new(api);
                if let Ok(mut current) = CURRENT_API.write() {
                    *current = Some(api.clone());
                }
                let _ = API.set(api.clone());
                let mut set = JoinSet::new();
                let api_ = api.clone();
                let updater_s_ = updater_s.clone();
                set.spawn(async move {
                    let search_results = api_.get_home(2).await;
                    match search_results {
                        Ok(e) => {
                            for playlist in e.playlists {
                                spawn_browse_playlist_task(
                                    playlist.clone(),
                                    api_.clone(),
                                    updater_s_.clone(),
                                )
                            }
                        }
                        Err(e) => {
                            error!("get_home {e:?}")
                        }
                    }
                });
                let api_ = api.clone();
                let updater_s_ = updater_s.clone();
                set.spawn(async move {
                    let search_results = api_.get_library(&Endpoint::MusicLikedPlaylists, 2).await;
                    match search_results {
                        Ok(e) => {
                            for playlist in e {
                                record_editable_playlist(&playlist);
                                spawn_browse_playlist_task(
                                    playlist.clone(),
                                    api_.clone(),
                                    updater_s_.clone(),
                                )
                            }
                        }
                        Err(e) => {
                            error!("MusicLikedPlaylists -> {e:?}");
                        }
                    }
                });
                let api_ = api.clone();
                let updater_s_ = updater_s.clone();
                set.spawn(async move {
                    let search_results = api_.get_library(&Endpoint::MusicLibraryLanding, 2).await;
                    match search_results {
                        Ok(e) => {
                            for playlist in e {
                                record_editable_playlist(&playlist);
                                spawn_browse_playlist_task(
                                    playlist.clone(),
                                    api_.clone(),
                                    updater_s_.clone(),
                                )
                            }
                        }
                        Err(e) => {
                            error!("MusicLibraryLanding -> {e:?}");
                        }
                    }
                });
                while let Some(res) = set.join_next().await {
                    if let Err(e) = res {
                        error!("API subtask failed: {e:?}");
                    }
                }
                let _ = updater_s.send(ManagerMessage::SetApiStatus(String::new()));
            }
            Err(e) => match &e {
                ytpapi2::YoutubeMusicError::NoCookieAttribute
                | ytpapi2::YoutubeMusicError::NoSapsidInCookie
                | ytpapi2::YoutubeMusicError::InvalidCookie(_)
                | ytpapi2::YoutubeMusicError::NeedToLogin
                | ytpapi2::YoutubeMusicError::CantFindInnerTubeApiKey(_)
                | ytpapi2::YoutubeMusicError::CantFindInnerTubeClientVersion(_)
                | ytpapi2::YoutubeMusicError::CantFindVisitorData(_)
                | ytpapi2::YoutubeMusicError::InvalidHeaders
                | ytpapi2::YoutubeMusicError::IoError(_) => {
                    clear_current_api();
                    error!("{}", get_text_cookies_expired_or_invalid());
                    error!("{e:?}");
                    let _ = updater_s.send(ManagerMessage::SetApiStatus(
                        "Offline mode (sign-in expired)".to_string(),
                    ));
                    let _ = updater_s.send(ManagerMessage::AuthError(
                        get_text_cookies_expired_or_invalid(),
                    ));
                }
                e => {
                    error!("{e:?}");
                    let _ =
                        updater_s.send(ManagerMessage::SetApiStatus("Offline mode".to_string()));
                }
            },
        }
        drop(guard);
    });
}

static BROWSED_PLAYLISTS: Lazy<Mutex<Vec<(String, String)>>> = Lazy::new(|| Mutex::new(vec![]));

fn spawn_browse_playlist_task(
    playlist: YoutubeMusicPlaylistRef,
    api: Arc<YoutubeMusicInstance>,
    updater_s: Sender<ManagerMessage>,
) {
    if playlist.browse_id.starts_with("UC") && CONFIG.player.hide_channels_on_homepage {
        log::info!(
            "Skipping channel (CONFIG) {} {}",
            playlist.name,
            playlist.browse_id
        );
        return;
    }
    if playlist.browse_id.starts_with("MPREb_") && CONFIG.player.hide_albums_on_homepage {
        log::info!(
            "Skipping album (CONFIG) {} {}",
            playlist.name,
            playlist.browse_id
        );
        return;
    }
    {
        let mut k = BROWSED_PLAYLISTS.lock().unwrap();
        if k.iter()
            .any(|(name, id)| name == &playlist.name && id == &playlist.browse_id)
        {
            return;
        }
        k.push((playlist.name.clone(), playlist.browse_id.clone()));
    }

    run_service(async move {
        let guard = format!("Browse playlist {} {}", playlist.name, playlist.browse_id);
        let guard = performance::guard(&guard);
        let permit = FETCH_LIMIT.acquire().await.unwrap();
        let videos = api.get_playlist(&playlist, 5).await;
        drop(permit);
        match videos {
            Ok(videos) => {
                if videos.len() < 2 {
                    info!("Playlist {} is too small so skipped", playlist.name);
                    return;
                }
                let _ = updater_s.send(
                    ManagerMessage::AddElementToChooser((
                        format!("{} ({})", playlist.name, playlist.subtitle),
                        videos,
                    ))
                    .pass_to(Screens::Playlist),
                );
            }
            Err(e) => {
                error!("{e:?}");
            }
        }

        drop(guard);
    });
}

pub fn retry_api_connection(updater_s: Sender<ManagerMessage>) {
    clear_current_api();
    crate::clear_runtime_cookies();
    if let Ok(mut browsed) = BROWSED_PLAYLISTS.lock() {
        browsed.clear();
    }
    if let Ok(mut editable) = EDITABLE_PLAYLISTS.write() {
        editable.clear();
    }
    spawn_api_task(updater_s);
}

pub fn spawn_rate_song(
    video: YoutubeMusicVideoRef,
    status: LikeStatus,
    updater_s: Sender<ManagerMessage>,
    action_sender: Sender<SoundAction>,
) {
    let Some(api) = current_api() else {
        let _ = updater_s.send(ManagerMessage::Toast(OFFLINE_TOAST.to_string()));
        return;
    };
    run_service(async move {
        match api.rate_song(&video.video_id, status).await {
            Ok(()) => {
                let _ = action_sender.send(SoundAction::SetTrackLike(video.video_id, status));
                let msg = match status {
                    LikeStatus::Like => format!("Liked: {}", video.title),
                    LikeStatus::Dislike => format!("Disliked: {}", video.title),
                    LikeStatus::Indifferent => format!("Removed rating: {}", video.title),
                };
                let _ = updater_s.send(ManagerMessage::Toast(msg));
            }
            Err(e) => {
                error!("rate_song failed for {}: {e:?}", video.video_id);
                let _ = updater_s.send(ManagerMessage::Toast(format!(
                    "Rating failed for '{}'",
                    video.title
                )));
            }
        }
    });
}

pub fn spawn_fetch_lyrics(video: YoutubeMusicVideoRef, updater_s: Sender<ManagerMessage>) {
    let Some(api) = current_api() else {
        let _ = updater_s.send(ManagerMessage::Toast(OFFLINE_TOAST.to_string()));
        return;
    };
    let _ = updater_s.send(ManagerMessage::OpenLyricsLoading {
        title: video.title.clone(),
        author: video.author.clone(),
    });
    run_service(async move {
        match api.get_lyrics(&video.video_id).await {
            Ok(lyrics) => {
                let _ = updater_s.send(ManagerMessage::ShowLyrics {
                    title: video.title,
                    author: video.author,
                    lyrics,
                    error: None,
                });
            }
            Err(e) => {
                error!("get_lyrics failed for {}: {e:?}", video.video_id);
                let _ = updater_s.send(ManagerMessage::ShowLyrics {
                    title: video.title,
                    author: video.author,
                    lyrics: None,
                    error: Some(format!("Failed to load lyrics: {e:?}")),
                });
            }
        }
    });
}

pub fn spawn_fetch_radio(
    video: YoutubeMusicVideoRef,
    updater_s: Sender<ManagerMessage>,
    action_sender: Sender<SoundAction>,
    announce: bool,
) {
    let Some(api) = current_api() else {
        if announce {
            let _ = updater_s.send(ManagerMessage::Toast(OFFLINE_TOAST.to_string()));
        }
        return;
    };
    if announce {
        let _ = updater_s.send(ManagerMessage::Toast("Loading radio tracks...".to_string()));
    }
    run_service(async move {
        match api.get_watch_playlist(&video.video_id, 20).await {
            Ok(tracks) => {
                if !tracks.is_empty() {
                    let _ = action_sender.send(SoundAction::AppendRadioTracks(tracks));
                } else if announce {
                    let _ =
                        updater_s.send(ManagerMessage::Toast("No radio tracks found".to_string()));
                }
            }
            Err(e) => {
                error!("get_watch_playlist failed for {}: {e:?}", video.video_id);
                if announce {
                    let _ = updater_s.send(ManagerMessage::Toast(
                        "Failed to load radio tracks".to_string(),
                    ));
                }
            }
        }
    });
}

pub fn spawn_add_to_playlist(
    playlist: YoutubeMusicPlaylistRef,
    video: YoutubeMusicVideoRef,
    updater_s: Sender<ManagerMessage>,
) {
    let Some(api) = current_api() else {
        let _ = updater_s.send(ManagerMessage::Toast(OFFLINE_TOAST.to_string()));
        return;
    };
    run_service(async move {
        match api
            .add_to_playlist(&playlist.browse_id, &video.video_id)
            .await
        {
            Ok(()) => {
                let _ = updater_s.send(ManagerMessage::Toast(format!(
                    "Added '{}' to '{}'",
                    video.title, playlist.name
                )));
            }
            Err(e) => {
                error!(
                    "add_to_playlist failed for {} -> {}: {e:?}",
                    video.video_id, playlist.browse_id
                );
                let _ = updater_s.send(ManagerMessage::Toast(format!(
                    "Failed to add '{}' to '{}'",
                    video.title, playlist.name
                )));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_video() -> YoutubeMusicVideoRef {
        YoutubeMusicVideoRef {
            title: "Test Song".to_string(),
            author: "Test Artist".to_string(),
            album: "Test Album".to_string(),
            video_id: "vid123".to_string(),
            duration: "3:21".to_string(),
        }
    }

    #[test]
    fn insert_editable_playlist_filters_and_deduplicates_normalized_ids() {
        let mut list = Vec::new();
        let liked = YoutubeMusicPlaylistRef {
            name: "Liked Music".to_string(),
            subtitle: "Auto".to_string(),
            browse_id: "VLLM".to_string(),
        };
        let album = YoutubeMusicPlaylistRef {
            name: "Album".to_string(),
            subtitle: "2024".to_string(),
            browse_id: "MPREb_123".to_string(),
        };
        let user_vl = YoutubeMusicPlaylistRef {
            name: "Road Trip".to_string(),
            subtitle: "Playlist".to_string(),
            browse_id: "VLPLroadtrip123".to_string(),
        };
        let user_dup = YoutubeMusicPlaylistRef {
            name: "Road Trip".to_string(),
            subtitle: "Playlist".to_string(),
            browse_id: "PLroadtrip123".to_string(),
        };
        let user_two = YoutubeMusicPlaylistRef {
            name: "Focus".to_string(),
            subtitle: "Playlist".to_string(),
            browse_id: "PLfocus456".to_string(),
        };

        insert_editable_playlist(&mut list, &liked);
        insert_editable_playlist(&mut list, &album);
        insert_editable_playlist(&mut list, &user_vl);
        insert_editable_playlist(&mut list, &user_dup);
        insert_editable_playlist(&mut list, &user_two);

        assert_eq!(list.len(), 2);
        assert_eq!(list[0].browse_id, "VLPLroadtrip123");
        assert_eq!(list[1].browse_id, "PLfocus456");
    }

    #[test]
    fn interactive_helpers_emit_offline_toast_when_disconnected() {
        let (updater_s, updater_r) = flume::unbounded();
        let (action_s, _action_r) = flume::unbounded();
        let video = sample_video();
        let playlist = YoutubeMusicPlaylistRef {
            name: "My List".to_string(),
            subtitle: String::new(),
            browse_id: "VLPLabc".to_string(),
        };

        spawn_rate_song(
            video.clone(),
            LikeStatus::Like,
            updater_s.clone(),
            action_s.clone(),
        );
        assert!(matches!(
            updater_r.try_recv().unwrap(),
            ManagerMessage::Toast(msg) if msg == OFFLINE_TOAST
        ));

        spawn_fetch_lyrics(video.clone(), updater_s.clone());
        assert!(matches!(
            updater_r.try_recv().unwrap(),
            ManagerMessage::Toast(msg) if msg == OFFLINE_TOAST
        ));

        spawn_fetch_radio(video.clone(), updater_s.clone(), action_s.clone(), true);
        assert!(matches!(
            updater_r.try_recv().unwrap(),
            ManagerMessage::Toast(msg) if msg == OFFLINE_TOAST
        ));

        spawn_fetch_radio(video.clone(), updater_s.clone(), action_s, false);
        assert!(updater_r.try_recv().is_err());

        spawn_add_to_playlist(playlist, video, updater_s);
        assert!(matches!(
            updater_r.try_recv().unwrap(),
            ManagerMessage::Toast(msg) if msg == OFFLINE_TOAST
        ));
    }
}
