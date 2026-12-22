#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub enum MusicDownloadStatus {
    NotDownloaded,
    Downloaded,
    Downloading(usize),
    DownloadFailed,
}

impl MusicDownloadStatus {
    /// Returns a compact Unicode status glyph for the track.
    ///
    /// `playing` is `Some(true)` when this track is active and playing,
    /// `Some(false)` when active and paused, or `None` when inactive.
    pub fn character(&self, playing: Option<bool>) -> String {
        match self {
            Self::Downloaded => match playing {
                Some(true) => "▶".to_string(),
                Some(false) => "⏸".to_string(),
                None => " ".to_string(),
            },
            Self::NotDownloaded => match playing {
                Some(true) => "▶".to_string(),
                Some(false) => "⏸".to_string(),
                None => "○".to_string(),
            },
            Self::Downloading(progress) => format!("↓ [{progress:02}%]"),
            Self::DownloadFailed => "!".to_string(),
        }
    }

    /// Returns a status indicator supporting both Unicode and ASCII-only accessibility modes.
    pub fn indicator(&self, is_active: bool, is_playing: bool, ascii: bool) -> String {
        let play_pause = match (is_playing, ascii) {
            (true, false) => "▶",
            (false, false) => "⏸",
            (true, true) => ">",
            (false, true) => "||",
        };

        if is_active {
            match self {
                Self::Downloaded => play_pause.to_string(),
                Self::Downloading(progress) => format!("{play_pause} [{progress:02}%]"),
                Self::NotDownloaded => {
                    if ascii {
                        "...".to_string()
                    } else {
                        "…".to_string()
                    }
                }
                Self::DownloadFailed => "!".to_string(),
            }
        } else {
            match self {
                Self::Downloaded => " ".to_string(),
                Self::NotDownloaded => {
                    if ascii {
                        ".".to_string()
                    } else {
                        "○".to_string()
                    }
                }
                Self::Downloading(progress) => {
                    if ascii {
                        format!("v [{progress:02}%]")
                    } else {
                        format!("↓ [{progress:02}%]")
                    }
                }
                Self::DownloadFailed => "!".to_string(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MusicDownloadStatus;

    #[test]
    fn character_downloaded_states() {
        assert_eq!(MusicDownloadStatus::Downloaded.character(Some(true)), "▶");
        assert_eq!(MusicDownloadStatus::Downloaded.character(Some(false)), "⏸");
        assert_eq!(MusicDownloadStatus::Downloaded.character(None), " ");
    }

    #[test]
    fn character_not_downloaded_states() {
        assert_eq!(
            MusicDownloadStatus::NotDownloaded.character(Some(true)),
            "▶"
        );
        assert_eq!(
            MusicDownloadStatus::NotDownloaded.character(Some(false)),
            "⏸"
        );
        assert_eq!(MusicDownloadStatus::NotDownloaded.character(None), "○");
    }

    #[test]
    fn character_downloading_and_failed_states() {
        assert_eq!(
            MusicDownloadStatus::Downloading(5).character(None),
            "↓ [05%]"
        );
        assert_eq!(
            MusicDownloadStatus::Downloading(42).character(Some(true)),
            "↓ [42%]"
        );
        assert_eq!(
            MusicDownloadStatus::Downloading(100).character(Some(false)),
            "↓ [100%]"
        );
        assert_eq!(MusicDownloadStatus::DownloadFailed.character(None), "!");
        assert_eq!(
            MusicDownloadStatus::DownloadFailed.character(Some(true)),
            "!"
        );
        assert_eq!(
            MusicDownloadStatus::DownloadFailed.character(Some(false)),
            "!"
        );
    }

    #[test]
    fn indicator_active_unicode() {
        assert_eq!(
            MusicDownloadStatus::Downloaded.indicator(true, true, false),
            "▶"
        );
        assert_eq!(
            MusicDownloadStatus::Downloaded.indicator(true, false, false),
            "⏸"
        );
        assert_eq!(
            MusicDownloadStatus::Downloading(7).indicator(true, true, false),
            "▶ [07%]"
        );
        assert_eq!(
            MusicDownloadStatus::Downloading(88).indicator(true, false, false),
            "⏸ [88%]"
        );
        assert_eq!(
            MusicDownloadStatus::NotDownloaded.indicator(true, true, false),
            "…"
        );
        assert_eq!(
            MusicDownloadStatus::NotDownloaded.indicator(true, false, false),
            "…"
        );
        assert_eq!(
            MusicDownloadStatus::DownloadFailed.indicator(true, true, false),
            "!"
        );
        assert_eq!(
            MusicDownloadStatus::DownloadFailed.indicator(true, false, false),
            "!"
        );
    }

    #[test]
    fn indicator_active_ascii() {
        assert_eq!(
            MusicDownloadStatus::Downloaded.indicator(true, true, true),
            ">"
        );
        assert_eq!(
            MusicDownloadStatus::Downloaded.indicator(true, false, true),
            "||"
        );
        assert_eq!(
            MusicDownloadStatus::Downloading(7).indicator(true, true, true),
            "> [07%]"
        );
        assert_eq!(
            MusicDownloadStatus::Downloading(88).indicator(true, false, true),
            "|| [88%]"
        );
        assert_eq!(
            MusicDownloadStatus::NotDownloaded.indicator(true, true, true),
            "..."
        );
        assert_eq!(
            MusicDownloadStatus::NotDownloaded.indicator(true, false, true),
            "..."
        );
        assert_eq!(
            MusicDownloadStatus::DownloadFailed.indicator(true, true, true),
            "!"
        );
        assert_eq!(
            MusicDownloadStatus::DownloadFailed.indicator(true, false, true),
            "!"
        );
    }

    #[test]
    fn indicator_inactive_unicode() {
        assert_eq!(
            MusicDownloadStatus::Downloaded.indicator(false, true, false),
            " "
        );
        assert_eq!(
            MusicDownloadStatus::Downloaded.indicator(false, false, false),
            " "
        );
        assert_eq!(
            MusicDownloadStatus::NotDownloaded.indicator(false, false, false),
            "○"
        );
        assert_eq!(
            MusicDownloadStatus::Downloading(0).indicator(false, false, false),
            "↓ [00%]"
        );
        assert_eq!(
            MusicDownloadStatus::Downloading(95).indicator(false, true, false),
            "↓ [95%]"
        );
        assert_eq!(
            MusicDownloadStatus::DownloadFailed.indicator(false, false, false),
            "!"
        );
    }

    #[test]
    fn indicator_inactive_ascii() {
        assert_eq!(
            MusicDownloadStatus::Downloaded.indicator(false, true, true),
            " "
        );
        assert_eq!(
            MusicDownloadStatus::Downloaded.indicator(false, false, true),
            " "
        );
        assert_eq!(
            MusicDownloadStatus::NotDownloaded.indicator(false, false, true),
            "."
        );
        assert_eq!(
            MusicDownloadStatus::Downloading(3).indicator(false, false, true),
            "v [03%]"
        );
        assert_eq!(
            MusicDownloadStatus::Downloading(100).indicator(false, true, true),
            "v [100%]"
        );
        assert_eq!(
            MusicDownloadStatus::DownloadFailed.indicator(false, false, true),
            "!"
        );
    }
}
