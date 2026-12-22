use std::path::Path;

use serde::{Deserialize, Serialize};
use ytpapi2::YoutubeMusicVideoRef;

use crate::atomic_write_json;

const SESSION_FILE: &str = "session.json";

/// Persisted playback session state for restoring queue and settings across restarts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionState {
    pub volume: u8,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat_mode: String,
    pub autoplay: bool,
    pub playlist_name: Option<String>,
    pub queue: Vec<YoutubeMusicVideoRef>,
    pub current_index: usize,
    pub elapsed_secs: u64,
    #[serde(default)]
    pub audio_device: Option<String>,
}

impl SessionState {
    /// Loads the saved session from `cache_dir/session.json`.
    /// Returns `None` if the file is missing, unreadable, or corrupt.
    pub fn load(cache_dir: &Path) -> Option<Self> {
        let path = cache_dir.join(SESSION_FILE);
        let content = std::fs::read_to_string(&path).ok()?;
        match serde_json::from_str(&content) {
            Ok(session) => Some(session),
            Err(err) => {
                log::warn!("Failed to parse session file {:?}: {err}", path);
                None
            }
        }
    }

    /// Saves the session atomically to `cache_dir/session.json`, creating parent directories
    /// if they do not exist.
    pub fn save(&self, cache_dir: &Path) -> std::io::Result<()> {
        atomic_write_json(cache_dir, SESSION_FILE, self)
    }
}

#[cfg(test)]
mod tests {
    use ytpapi2::YoutubeMusicVideoRef;

    use super::{SESSION_FILE, SessionState};
    use crate::test_support::TestTempDir;

    fn sample_session() -> SessionState {
        SessionState {
            volume: 65,
            muted: true,
            shuffle: true,
            repeat_mode: "all".to_string(),
            autoplay: true,
            playlist_name: Some("Focus Beats".to_string()),
            queue: vec![
                YoutubeMusicVideoRef {
                    title: "Track One".to_string(),
                    author: "Artist A".to_string(),
                    album: "Album A".to_string(),
                    video_id: "abc123".to_string(),
                    duration: "3:20".to_string(),
                },
                YoutubeMusicVideoRef {
                    title: "Track Two".to_string(),
                    author: "Artist B".to_string(),
                    album: "Album B".to_string(),
                    video_id: "def456".to_string(),
                    duration: "4:10".to_string(),
                },
            ],
            current_index: 1,
            elapsed_secs: 42,
            audio_device: Some("USB Audio DAC".to_string()),
        }
    }

    #[test]
    fn session_save_and_load_round_trip_and_overwrite() {
        let dir = TestTempDir::new("session_round_trip");
        // Verify nested nonexistent parent directories are created automatically.
        let nested_cache = dir.path().join("nested").join("cache");

        let original = sample_session();
        original
            .save(&nested_cache)
            .expect("save session to nested dir");

        let loaded = SessionState::load(&nested_cache);
        assert_eq!(loaded, Some(original.clone()));

        // Verify no leftover temp files remain in cache_dir.
        let entries: Vec<_> = std::fs::read_dir(&nested_cache)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec![SESSION_FILE.to_string()]);

        // Overwrite atomically with updated state.
        let mut updated = original;
        updated.muted = false;
        updated.volume = 80;
        updated.repeat_mode = "one".to_string();
        updated.elapsed_secs = 99;
        updated.audio_device = None;
        updated.save(&nested_cache).expect("overwrite session");

        assert_eq!(SessionState::load(&nested_cache), Some(updated));
    }

    #[test]
    fn session_load_missing_returns_none() {
        let dir = TestTempDir::new("session_missing");
        assert_eq!(SessionState::load(dir.path()), None);
        assert_eq!(SessionState::load(&dir.path().join("nonexistent")), None);
    }

    #[test]
    fn session_load_corrupt_returns_none() {
        let dir = TestTempDir::new("session_corrupt");
        std::fs::write(dir.path().join(SESSION_FILE), "{ not valid json").unwrap();
        assert_eq!(SessionState::load(dir.path()), None);

        std::fs::write(dir.path().join(SESSION_FILE), "{}").unwrap();
        assert_eq!(SessionState::load(dir.path()), None);
    }

    #[test]
    fn session_load_defaults_missing_audio_device_to_none() {
        let dir = TestTempDir::new("session_default_device");
        let legacy_json = r#"{
            "volume": 50,
            "muted": false,
            "shuffle": false,
            "repeat_mode": "off",
            "autoplay": false,
            "playlist_name": null,
            "queue": [],
            "current_index": 0,
            "elapsed_secs": 0
        }"#;
        std::fs::write(dir.path().join(SESSION_FILE), legacy_json).unwrap();

        let loaded = SessionState::load(dir.path()).expect("load legacy session");
        assert_eq!(loaded.audio_device, None);
        assert_eq!(loaded.volume, 50);
        assert_eq!(loaded.repeat_mode, "off");
    }
}
