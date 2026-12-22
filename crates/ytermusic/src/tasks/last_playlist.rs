use flume::Sender;
use log::info;
use ytpapi2::YoutubeMusicVideoRef;

use crate::{
    consts::CACHE_DIR,
    run_service,
    structures::performance,
    term::{ManagerMessage, Screens},
};

fn same_playlist_name(session_name: Option<&str>, last_playlist_name: &str) -> bool {
    let Some(session_name) = session_name else {
        return false;
    };
    let norm_session = session_name
        .strip_prefix("Last playlist: ")
        .unwrap_or(session_name);
    let norm_last = last_playlist_name
        .strip_prefix("Last playlist: ")
        .unwrap_or(last_playlist_name);
    norm_session == norm_last
}

pub fn spawn_last_playlist_task(updater_s: Sender<ManagerMessage>) {
    run_service(async move {
        let guard = performance::guard("Last playlist");
        info!("Last playlist task on");

        let mut session_playlist_name: Option<String> = None;
        if let Some(session) = database::SessionState::load(&CACHE_DIR) {
            if !session.queue.is_empty() {
                session_playlist_name = session.playlist_name.clone();
                let _ = updater_s.send(ManagerMessage::AddSessionResumeToChooser(session));
            }
        }

        if let Ok(raw) = std::fs::read_to_string(CACHE_DIR.join("last-playlist.json")) {
            if let Ok(mut playlist) =
                serde_json::from_str::<(String, Vec<YoutubeMusicVideoRef>)>(&raw)
            {
                if !playlist.1.is_empty()
                    && !same_playlist_name(session_playlist_name.as_deref(), &playlist.0)
                {
                    if !playlist.0.starts_with("Last playlist: ") {
                        playlist.0 = format!("Last playlist: {}", playlist.0);
                    }
                    let _ = updater_s.send(
                        ManagerMessage::AddElementToChooser(playlist).pass_to(Screens::Playlist),
                    );
                }
            }
        }

        drop(guard);
    });
}

#[cfg(test)]
mod tests {
    use super::same_playlist_name;

    #[test]
    fn duplicate_playlist_name_matching_ignores_last_playlist_prefix() {
        assert!(same_playlist_name(Some("Focus Mix"), "Focus Mix"));
        assert!(same_playlist_name(
            Some("Last playlist: Focus Mix"),
            "Focus Mix"
        ));
        assert!(same_playlist_name(
            Some("Focus Mix"),
            "Last playlist: Focus Mix"
        ));
        assert!(!same_playlist_name(Some("Workout"), "Focus Mix"));
        assert!(!same_playlist_name(None, "Focus Mix"));
    }
}
