use std::sync::RwLock;

use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PlayerStatusSnapshot {
    pub state: String, // "playing" | "paused" | "buffering" | "stopped"
    pub title: Option<String>,
    pub author: Option<String>,
    pub album: Option<String>,
    pub video_id: Option<String>,
    pub elapsed_secs: u64,
    pub duration_secs: u64,
    pub volume: u8,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: String, // "off" | "all" | "one"
    pub autoplay: bool,
    pub queue_index: usize,
    pub queue_len: usize,
    pub audio_device: Option<String>,
}

#[allow(dead_code)]
pub static PLAYER_STATUS: Lazy<RwLock<PlayerStatusSnapshot>> =
    Lazy::new(|| RwLock::new(PlayerStatusSnapshot::default()));
