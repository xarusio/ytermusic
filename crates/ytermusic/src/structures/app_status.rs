use common_structs::{AppStatus, MusicDownloadStatus};
use ratatui::style::{Modifier, Style};

pub trait MusicDownloadStatusExt {
    fn style(&self, playing: Option<bool>) -> Style;
}

pub trait AppStatusExt {
    fn style(&self) -> Style;
}

use crate::consts::CONFIG;

impl MusicDownloadStatusExt for MusicDownloadStatus {
    fn style(&self, playing: Option<bool>) -> Style {
        let theme = CONFIG.player.resolved_styles();
        let k = match self {
            Self::NotDownloaded => theme.text_waiting,
            Self::Downloaded => {
                if let Some(e) = playing {
                    if e {
                        theme.text_playing
                    } else {
                        theme.text_paused
                    }
                } else {
                    theme.text_next
                }
            }
            Self::Downloading(_) => theme.text_downloading,
            Self::DownloadFailed => theme.text_error,
        };
        if playing.is_some() {
            k.add_modifier(Modifier::BOLD)
        } else {
            k
        }
    }
}

impl AppStatusExt for AppStatus {
    fn style(&self) -> Style {
        let theme = CONFIG.player.resolved_styles();
        match self {
            Self::Paused => theme.gauge_paused,
            Self::Playing => theme.gauge_playing,
            Self::NoMusic => theme.gauge_nomusic,
        }
    }
}
