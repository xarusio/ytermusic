use std::path::Path;

use log::{info, warn};

use crate::{
    consts::{CACHE_DIR, CONFIG},
    run_service,
    structures::performance,
    DATABASE,
};

/// Removes orphan `.mp4` files in `cache_dir/downloads` that have no matching `.json` metadata file.
fn clean_incomplete_downloads(cache_dir: &Path) {
    let downloads_dir = cache_dir.join("downloads");
    let entries = match std::fs::read_dir(&downloads_dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
        Err(err) => {
            warn!(
                "Failed to read downloads directory {:?}: {err}",
                downloads_dir
            );
            return;
        }
    };

    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("mp4") {
            let mut json_path = path.clone();
            json_path.set_extension("json");
            if !json_path.exists() {
                if let Err(err) = std::fs::remove_file(&path) {
                    warn!("Failed to remove incomplete download {:?}: {err}", path);
                }
            }
        }
    }
}

/// This function is called on start to clean the database and the files
/// that are incompletely downloaded due to a crash, and enforce the LRU cache limit.
pub fn spawn_clean_task() {
    run_service(async move {
        let guard = performance::guard("Clean task");
        let max_cache_mb = CONFIG.global.max_cache_size_mb;
        let _ = tokio::task::spawn_blocking(move || {
            clean_incomplete_downloads(&CACHE_DIR);

            let report = database::enforce_cache_limit(&CACHE_DIR, max_cache_mb, &[]);
            if !report.evicted_video_ids.is_empty() {
                info!(
                    "Evicted {} cached tracks on startup (freed {} bytes, remaining {} bytes)",
                    report.evicted_video_ids.len(),
                    report.freed_bytes,
                    report.remaining_bytes
                );
                let has_loaded_entries = !DATABASE.read().is_empty();
                if has_loaded_entries {
                    DATABASE.remove_video_ids(&report.evicted_video_ids);
                }
            }
        })
        .await;
        drop(guard);
    });
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    use super::clean_incomplete_downloads;

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ytermusic_clean_{prefix}_{}_{seq}",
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

    #[test]
    fn clean_handles_missing_downloads_dir_without_panicking() {
        let tmp = TempDirGuard::new("missing");
        clean_incomplete_downloads(&tmp.0);
    }

    #[test]
    fn clean_removes_only_orphan_mp4_files() {
        let tmp = TempDirGuard::new("orphans");
        let downloads = tmp.0.join("downloads");
        fs::create_dir_all(&downloads).unwrap();

        let orphan_mp4 = downloads.join("orphan.mp4");
        let complete_mp4 = downloads.join("complete.mp4");
        let complete_json = downloads.join("complete.json");
        fs::write(&orphan_mp4, b"partial").unwrap();
        fs::write(&complete_mp4, b"complete").unwrap();
        fs::write(&complete_json, b"{}").unwrap();

        clean_incomplete_downloads(&tmp.0);

        assert!(!orphan_mp4.exists());
        assert!(complete_mp4.exists());
        assert!(complete_json.exists());
    }
}
