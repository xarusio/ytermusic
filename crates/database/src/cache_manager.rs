use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::atomic_write_json;

const CACHE_META_FILE: &str = "cache_meta.json";
const DOWNLOADS_DIR: &str = "downloads";

/// Persistent cache metadata tracking LRU access times and offline-pinned playlists.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CacheMeta {
    #[serde(default)]
    pub last_accessed: HashMap<String, u64>,
    #[serde(default)]
    pub pinned_playlists: HashMap<String, Vec<String>>,
}

/// Summary of an LRU cache eviction pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EvictionReport {
    pub evicted_video_ids: Vec<String>,
    pub freed_bytes: u64,
    pub remaining_bytes: u64,
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Loads `cache_dir/cache_meta.json`, returning [`CacheMeta::default()`] if missing or corrupt.
pub fn load_cache_meta(cache_dir: &Path) -> CacheMeta {
    let path = cache_dir.join(CACHE_META_FILE);
    let Ok(content) = std::fs::read_to_string(&path) else {
        return CacheMeta::default();
    };
    match serde_json::from_str(&content) {
        Ok(meta) => meta,
        Err(err) => {
            log::warn!("Failed to parse cache metadata {:?}: {err}", path);
            CacheMeta::default()
        }
    }
}

/// Saves cache metadata atomically to `cache_dir/cache_meta.json`.
pub fn save_cache_meta(cache_dir: &Path, meta: &CacheMeta) -> std::io::Result<()> {
    atomic_write_json(cache_dir, CACHE_META_FILE, meta)
}

/// Updates `last_accessed` for `video_id` to the current Unix timestamp (seconds) and saves.
pub fn touch_video(cache_dir: &Path, video_id: &str) {
    let mut meta = load_cache_meta(cache_dir);
    meta.last_accessed
        .insert(video_id.to_string(), now_unix_secs());
    if let Err(err) = save_cache_meta(cache_dir, &meta) {
        log::warn!("Failed to save cache metadata after touching {video_id}: {err}");
    }
}

/// Returns whether `playlist_name` is currently pinned for offline retention.
pub fn is_playlist_pinned(cache_dir: &Path, playlist_name: &str) -> bool {
    load_cache_meta(cache_dir)
        .pinned_playlists
        .contains_key(playlist_name)
}

/// Returns the set of all video IDs protected by any pinned playlist.
pub fn pinned_video_ids(cache_dir: &Path) -> HashSet<String> {
    load_cache_meta(cache_dir)
        .pinned_playlists
        .into_values()
        .flatten()
        .collect()
}

/// Toggles offline pinning for `playlist_name`.
/// Inserts the playlist and returns `Ok(true)` if absent; removes it and returns `Ok(false)` if present.
pub fn toggle_pin_playlist(
    cache_dir: &Path,
    playlist_name: &str,
    video_ids: &[String],
) -> std::io::Result<bool> {
    let mut meta = load_cache_meta(cache_dir);
    let pinned = if meta.pinned_playlists.remove(playlist_name).is_some() {
        false
    } else {
        meta.pinned_playlists
            .insert(playlist_name.to_string(), video_ids.to_vec());
        true
    };
    save_cache_meta(cache_dir, &meta)?;
    Ok(pinned)
}

/// Sums the byte sizes of all `.mp4` and `.json` files in `cache_dir/downloads`.
/// Returns `0` if the downloads directory does not exist or cannot be read.
pub fn cache_disk_usage_bytes(cache_dir: &Path) -> u64 {
    let downloads_dir = cache_dir.join(DOWNLOADS_DIR);
    let Ok(entries) = std::fs::read_dir(&downloads_dir) else {
        return 0;
    };

    let mut total: u64 = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if !matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("mp4" | "json")
        ) {
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
        {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

struct EvictionCandidate {
    video_id: String,
    access_time: u64,
    mp4_path: PathBuf,
    json_path: PathBuf,
    mp4_size: u64,
    json_size: u64,
}

/// Evicts the least-recently-used unpinned, unprotected cached downloads until total cache size
/// is at or below `max_mb` MiB (or no evictable candidates remain).
///
/// If `max_mb == 0`, eviction is disabled and no files are deleted.
pub fn enforce_cache_limit(
    cache_dir: &Path,
    max_mb: u64,
    protected_video_ids: &[String],
) -> EvictionReport {
    let mut remaining_bytes = cache_disk_usage_bytes(cache_dir);
    if max_mb == 0 {
        return EvictionReport {
            evicted_video_ids: Vec::new(),
            freed_bytes: 0,
            remaining_bytes,
        };
    }

    let target_bytes = max_mb.saturating_mul(1024 * 1024);
    if remaining_bytes <= target_bytes {
        return EvictionReport {
            evicted_video_ids: Vec::new(),
            freed_bytes: 0,
            remaining_bytes,
        };
    }

    let downloads_dir = cache_dir.join(DOWNLOADS_DIR);
    let Ok(entries) = std::fs::read_dir(&downloads_dir) else {
        return EvictionReport {
            evicted_video_ids: Vec::new(),
            freed_bytes: 0,
            remaining_bytes: 0,
        };
    };

    let mut meta = load_cache_meta(cache_dir);
    let mut protected: HashSet<String> =
        meta.pinned_playlists.values().flatten().cloned().collect();
    protected.extend(protected_video_ids.iter().cloned());

    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if file_name.ends_with(".part") {
            continue;
        }
        if path.extension().and_then(|ext| ext.to_str()) != Some("mp4") {
            continue;
        }
        let Ok(mp4_meta) = entry.metadata() else {
            continue;
        };
        if !mp4_meta.is_file() {
            continue;
        }
        let Some(video_id) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if video_id.is_empty() || protected.contains(video_id) {
            continue;
        }

        let mp4_size = mp4_meta.len();
        let json_path = downloads_dir.join(format!("{video_id}.json"));
        let json_size = std::fs::metadata(&json_path)
            .ok()
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .unwrap_or(0);

        let access_time = meta
            .last_accessed
            .get(video_id)
            .copied()
            .unwrap_or_else(|| {
                mp4_meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0)
            });

        candidates.push(EvictionCandidate {
            video_id: video_id.to_string(),
            access_time,
            mp4_path: path,
            json_path,
            mp4_size,
            json_size,
        });
    }

    candidates.sort_by(|a, b| {
        a.access_time
            .cmp(&b.access_time)
            .then_with(|| a.video_id.cmp(&b.video_id))
    });

    let mut evicted_video_ids = Vec::new();
    let mut freed_bytes: u64 = 0;

    for candidate in candidates {
        if remaining_bytes <= target_bytes {
            break;
        }

        let mut candidate_freed: u64 = 0;
        match std::fs::remove_file(&candidate.mp4_path) {
            Ok(()) => {
                candidate_freed = candidate_freed.saturating_add(candidate.mp4_size);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                log::warn!(
                    "Failed to evict cached audio {:?}: {err}",
                    candidate.mp4_path
                );
                continue;
            }
        }

        match std::fs::remove_file(&candidate.json_path) {
            Ok(()) => {
                candidate_freed = candidate_freed.saturating_add(candidate.json_size);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                log::warn!(
                    "Failed to evict cached metadata {:?}: {err}",
                    candidate.json_path
                );
            }
        }

        meta.last_accessed.remove(&candidate.video_id);
        evicted_video_ids.push(candidate.video_id);
        freed_bytes = freed_bytes.saturating_add(candidate_freed);
        remaining_bytes = remaining_bytes.saturating_sub(candidate_freed);
    }

    if !evicted_video_ids.is_empty()
        && let Err(err) = save_cache_meta(cache_dir, &meta)
    {
        log::warn!("Failed to save cache metadata after eviction: {err}");
    }

    EvictionReport {
        evicted_video_ids,
        freed_bytes,
        remaining_bytes,
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, path::Path};

    use super::{
        CACHE_META_FILE, CacheMeta, DOWNLOADS_DIR, EvictionReport, cache_disk_usage_bytes,
        enforce_cache_limit, is_playlist_pinned, load_cache_meta, pinned_video_ids,
        save_cache_meta, toggle_pin_playlist, touch_video,
    };
    use crate::test_support::TestTempDir;

    fn create_cached_video(cache_dir: &Path, video_id: &str, mp4_bytes: usize, json_bytes: usize) {
        let downloads = cache_dir.join(DOWNLOADS_DIR);
        std::fs::create_dir_all(&downloads).unwrap();
        std::fs::write(
            downloads.join(format!("{video_id}.mp4")),
            vec![0u8; mp4_bytes],
        )
        .unwrap();
        std::fs::write(
            downloads.join(format!("{video_id}.json")),
            vec![b' '; json_bytes],
        )
        .unwrap();
    }

    #[test]
    fn load_cache_meta_missing_and_corrupt_returns_default() {
        let dir = TestTempDir::new("meta_missing_corrupt");
        assert_eq!(load_cache_meta(dir.path()), CacheMeta::default());

        std::fs::write(dir.path().join(CACHE_META_FILE), "{ broken json").unwrap();
        assert_eq!(load_cache_meta(dir.path()), CacheMeta::default());
    }

    #[test]
    fn toggle_pin_playlist_and_is_playlist_pinned() {
        let dir = TestTempDir::new("pin_playlist");

        assert!(!is_playlist_pinned(dir.path(), "Chill"));
        assert!(pinned_video_ids(dir.path()).is_empty());

        let pinned = toggle_pin_playlist(dir.path(), "Chill", &["v1".into(), "v2".into()])
            .expect("pin Chill");
        assert!(pinned);
        assert!(is_playlist_pinned(dir.path(), "Chill"));
        assert_eq!(
            pinned_video_ids(dir.path()),
            HashSet::from(["v1".to_string(), "v2".to_string()])
        );

        let pinned_workout =
            toggle_pin_playlist(dir.path(), "Workout", &["v2".into(), "v3".into()])
                .expect("pin Workout");
        assert!(pinned_workout);
        assert_eq!(
            pinned_video_ids(dir.path()),
            HashSet::from(["v1".to_string(), "v2".to_string(), "v3".to_string()])
        );

        let still_pinned = toggle_pin_playlist(dir.path(), "Chill", &["v1".into(), "v2".into()])
            .expect("unpin Chill");
        assert!(!still_pinned);
        assert!(!is_playlist_pinned(dir.path(), "Chill"));
        assert!(is_playlist_pinned(dir.path(), "Workout"));
        assert_eq!(
            pinned_video_ids(dir.path()),
            HashSet::from(["v2".to_string(), "v3".to_string()])
        );
    }

    #[test]
    fn touch_video_persists_timestamp_without_clobbering_other_fields() {
        let dir = TestTempDir::new("touch_video");
        toggle_pin_playlist(dir.path(), "Favorites", &["fav1".into()]).unwrap();

        touch_video(dir.path(), "vid_a");
        touch_video(dir.path(), "vid_b");

        let meta = load_cache_meta(dir.path());
        assert!(meta.last_accessed.get("vid_a").copied().unwrap_or(0) > 0);
        assert!(meta.last_accessed.get("vid_b").copied().unwrap_or(0) > 0);
        assert!(meta.pinned_playlists.contains_key("Favorites"));
    }

    #[test]
    fn cache_disk_usage_counts_only_mp4_and_json() {
        let dir = TestTempDir::new("disk_usage");
        assert_eq!(cache_disk_usage_bytes(dir.path()), 0);

        create_cached_video(dir.path(), "v1", 1000, 250);
        let downloads = dir.path().join(DOWNLOADS_DIR);
        std::fs::write(downloads.join("v2.mp4.part"), vec![0u8; 5000]).unwrap();
        std::fs::write(downloads.join("notes.txt"), b"ignore me").unwrap();
        std::fs::create_dir_all(downloads.join("nested.mp4")).unwrap();

        assert_eq!(cache_disk_usage_bytes(dir.path()), 1250);
    }

    #[test]
    fn enforce_cache_limit_zero_is_noop() {
        let dir = TestTempDir::new("evict_zero");
        let chunk = 700 * 1024;
        create_cached_video(dir.path(), "v1", chunk, 100);
        create_cached_video(dir.path(), "v2", chunk, 100);

        let initial_bytes = cache_disk_usage_bytes(dir.path());
        let report = enforce_cache_limit(dir.path(), 0, &[]);

        assert_eq!(
            report,
            EvictionReport {
                evicted_video_ids: vec![],
                freed_bytes: 0,
                remaining_bytes: initial_bytes,
            }
        );
        let downloads = dir.path().join(DOWNLOADS_DIR);
        assert!(downloads.join("v1.mp4").exists());
        assert!(downloads.join("v1.json").exists());
        assert!(downloads.join("v2.mp4").exists());
        assert!(downloads.join("v2.json").exists());
    }

    #[test]
    fn enforce_cache_limit_evicts_lru_and_deletes_mp4_and_json_while_skipping_part() {
        let dir = TestTempDir::new("evict_lru");
        let mp4_size = 600 * 1024;
        let json_size = 256;
        let entry_size = (mp4_size + json_size) as u64;

        create_cached_video(dir.path(), "v_oldest", mp4_size, json_size);
        create_cached_video(dir.path(), "v_middle", mp4_size, json_size);
        create_cached_video(dir.path(), "v_newest", mp4_size, json_size);

        // Partial in-progress file must never be evicted or counted.
        let downloads = dir.path().join(DOWNLOADS_DIR);
        std::fs::write(downloads.join("v_active.mp4.part"), vec![0u8; 1024 * 1024]).unwrap();

        let mut meta = CacheMeta::default();
        meta.last_accessed.insert("v_oldest".to_string(), 100);
        meta.last_accessed.insert("v_middle".to_string(), 200);
        meta.last_accessed.insert("v_newest".to_string(), 300);
        save_cache_meta(dir.path(), &meta).unwrap();

        // Total is ~1.8 MiB; limit 1 MiB should evict v_oldest then v_middle, keeping v_newest.
        let report = enforce_cache_limit(dir.path(), 1, &[]);

        assert_eq!(
            report.evicted_video_ids,
            vec!["v_oldest".to_string(), "v_middle".to_string()]
        );
        assert_eq!(report.freed_bytes, entry_size * 2);
        assert_eq!(report.remaining_bytes, entry_size);
        assert_eq!(report.remaining_bytes, cache_disk_usage_bytes(dir.path()));

        assert!(!downloads.join("v_oldest.mp4").exists());
        assert!(!downloads.join("v_oldest.json").exists());
        assert!(!downloads.join("v_middle.mp4").exists());
        assert!(!downloads.join("v_middle.json").exists());
        assert!(downloads.join("v_newest.mp4").exists());
        assert!(downloads.join("v_newest.json").exists());
        assert!(downloads.join("v_active.mp4.part").exists());

        let updated_meta = load_cache_meta(dir.path());
        assert!(!updated_meta.last_accessed.contains_key("v_oldest"));
        assert!(!updated_meta.last_accessed.contains_key("v_middle"));
        assert_eq!(updated_meta.last_accessed.get("v_newest"), Some(&300));
    }

    #[test]
    fn enforce_cache_limit_respects_pinned_and_protected_videos() {
        let dir = TestTempDir::new("evict_protected");
        let mp4_size = 600 * 1024;
        let json_size = 128;
        let entry_size = (mp4_size + json_size) as u64;

        create_cached_video(dir.path(), "v_pinned", mp4_size, json_size);
        create_cached_video(dir.path(), "v_protected", mp4_size, json_size);
        create_cached_video(dir.path(), "v_evict_1", mp4_size, json_size);
        create_cached_video(dir.path(), "v_evict_2", mp4_size, json_size);

        let mut meta = CacheMeta::default();
        meta.last_accessed.insert("v_pinned".to_string(), 10);
        meta.last_accessed.insert("v_protected".to_string(), 20);
        meta.last_accessed.insert("v_evict_1".to_string(), 30);
        meta.last_accessed.insert("v_evict_2".to_string(), 40);
        meta.pinned_playlists
            .insert("Offline Mix".to_string(), vec!["v_pinned".to_string()]);
        save_cache_meta(dir.path(), &meta).unwrap();

        // Even though v_pinned + v_protected (~1.2 MiB) exceed 1 MiB, neither may be evicted.
        let report = enforce_cache_limit(dir.path(), 1, &["v_protected".to_string()]);

        assert_eq!(
            report.evicted_video_ids,
            vec!["v_evict_1".to_string(), "v_evict_2".to_string()]
        );
        assert_eq!(report.freed_bytes, entry_size * 2);
        assert_eq!(report.remaining_bytes, entry_size * 2);
        assert_eq!(report.remaining_bytes, cache_disk_usage_bytes(dir.path()));

        let downloads = dir.path().join(DOWNLOADS_DIR);
        assert!(downloads.join("v_pinned.mp4").exists());
        assert!(downloads.join("v_pinned.json").exists());
        assert!(downloads.join("v_protected.mp4").exists());
        assert!(downloads.join("v_protected.json").exists());
        assert!(!downloads.join("v_evict_1.mp4").exists());
        assert!(!downloads.join("v_evict_1.json").exists());
        assert!(!downloads.join("v_evict_2.mp4").exists());
        assert!(!downloads.join("v_evict_2.json").exists());

        let updated_meta = load_cache_meta(dir.path());
        assert!(updated_meta.last_accessed.contains_key("v_pinned"));
        assert!(updated_meta.last_accessed.contains_key("v_protected"));
        assert!(!updated_meta.last_accessed.contains_key("v_evict_1"));
        assert!(!updated_meta.last_accessed.contains_key("v_evict_2"));
    }

    #[test]
    fn enforce_cache_limit_falls_back_to_file_mtime_when_untracked() {
        let dir = TestTempDir::new("evict_mtime_fallback");
        let mp4_size = 700 * 1024;
        let json_size = 64;

        create_cached_video(dir.path(), "v_untracked", mp4_size, json_size);
        create_cached_video(dir.path(), "v_future_tracked", mp4_size, json_size);

        let mut meta = CacheMeta::default();
        // Give v_future_tracked a timestamp guaranteed newer than v_untracked's file mtime.
        meta.last_accessed
            .insert("v_future_tracked".to_string(), u64::MAX - 10);
        save_cache_meta(dir.path(), &meta).unwrap();

        let report = enforce_cache_limit(dir.path(), 1, &[]);
        assert_eq!(report.evicted_video_ids, vec!["v_untracked".to_string()]);

        let downloads = dir.path().join(DOWNLOADS_DIR);
        assert!(!downloads.join("v_untracked.mp4").exists());
        assert!(!downloads.join("v_untracked.json").exists());
        assert!(downloads.join("v_future_tracked.mp4").exists());
        assert!(downloads.join("v_future_tracked.json").exists());
    }
}
