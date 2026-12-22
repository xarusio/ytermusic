use std::{
    collections::HashSet,
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

use serde::Serialize;

pub mod cache_manager;
mod reader;
pub mod session;
mod writer;

pub use cache_manager::{
    CacheMeta, EvictionReport, cache_disk_usage_bytes, enforce_cache_limit, is_playlist_pinned,
    load_cache_meta, pinned_video_ids, save_cache_meta, toggle_pin_playlist, touch_video,
};
pub use session::SessionState;
pub use writer::write_video;
use ytpapi2::YoutubeMusicVideoRef;

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Serializes `value` as pretty JSON and writes it atomically to `dir/filename`
/// via a unique temp file in `dir` followed by rename.
pub(crate) fn atomic_write_json<T: Serialize>(
    dir: &Path,
    filename: &str,
    value: &T,
) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;

    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!(".{filename}.{}.{seq}.tmp", std::process::id()));
    let target_path = dir.join(filename);

    let write_result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(&bytes)?;
        file.flush()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp_path, &target_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
}

pub struct YTLocalDatabase {
    cache_dir: PathBuf,
    references: RwLock<Vec<YoutubeMusicVideoRef>>,
}

impl YTLocalDatabase {
    pub fn new(cache_dir: PathBuf) -> Self {
        Self {
            cache_dir,
            references: RwLock::new(Vec::new()),
        }
    }

    pub fn clone_from(&self, videos: &Vec<YoutubeMusicVideoRef>) {
        self.references.write().unwrap().clone_from(videos);
    }

    pub fn remove_video(&self, video: &YoutubeMusicVideoRef) {
        let mut database = self.references.write().unwrap();
        database.retain(|v| v.video_id != video.video_id);
        drop(database);
        self.write();
    }

    /// Removes all entries whose `video_id` is in `video_ids` and persists `db.bin` once.
    /// Does nothing if `video_ids` is empty.
    pub fn remove_video_ids(&self, video_ids: &[String]) {
        if video_ids.is_empty() {
            return;
        }
        let ids: HashSet<&str> = video_ids.iter().map(String::as_str).collect();
        let mut database = self.references.write().unwrap();
        database.retain(|v| !ids.contains(v.video_id.as_str()));
        drop(database);
        self.write();
    }

    pub fn append(&self, video: YoutubeMusicVideoRef) {
        let mut file = OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.cache_dir.join("db.bin"))
            .unwrap();
        write_video(&mut file, &video);
        self.references.write().unwrap().push(video);
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::{
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
    };

    static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

    pub(crate) struct TestTempDir {
        path: PathBuf,
    }

    impl TestTempDir {
        pub(crate) fn new(prefix: &str) -> Self {
            let seq = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "ytermusic_database_{prefix}_{}_{seq}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }

        pub(crate) fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use ytpapi2::YoutubeMusicVideoRef;

    use super::{YTLocalDatabase, test_support::TestTempDir};

    fn sample_video(id: &str) -> YoutubeMusicVideoRef {
        YoutubeMusicVideoRef {
            title: format!("Title {id}"),
            author: format!("Author {id}"),
            album: format!("Album {id}"),
            video_id: id.to_string(),
            duration: "3:45".to_string(),
        }
    }

    #[test]
    fn remove_video_ids_removes_matching_and_persists_once() {
        let dir = TestTempDir::new("remove_video_ids");
        let db = YTLocalDatabase::new(dir.path().to_path_buf());

        let v1 = sample_video("vid1");
        let v2 = sample_video("vid2");
        let v3 = sample_video("vid3");
        db.append(v1);
        db.append(v2.clone());
        db.append(v3);

        // Empty slice should be a no-op.
        db.remove_video_ids(&[]);
        assert_eq!(db.read().len(), 3);

        db.remove_video_ids(&["vid1".into(), "vid3".into(), "missing".into()]);
        assert_eq!(*db.read(), vec![v2.clone()]);

        // Reload from db.bin in a fresh YTLocalDatabase instance to verify persistence.
        let reloaded = YTLocalDatabase::new(dir.path().to_path_buf());
        assert!(reloaded.load());
        assert_eq!(*reloaded.read(), vec![v2]);
    }
}
