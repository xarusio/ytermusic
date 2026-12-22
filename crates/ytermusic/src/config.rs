use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use log::{info, warn};
use ratatui::style::{Color, Modifier, Style};
use serde::{Deserialize, Serialize};

use crate::utils::{get_project_dirs, no_color_env_active};

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DownloaderConfig {
    #[default]
    Ytdlp,
    RustyYtdl,
}

#[derive(Debug, Deserialize, Serialize)]
#[non_exhaustive]
pub struct GlobalConfig {
    /// Maximum number of parallel downloads.
    /// If your downloads are failing, try lowering
    /// this.
    /// Default value is 4.
    #[serde(default = "parallel_downloads")]
    pub parallel_downloads: u16,
    #[serde(default)]
    pub downloader: DownloaderConfig,
    /// Maximum number of playlists fetched from the API at the same time.
    /// Lower values use less memory but fill the playlist list slower.
    /// Default value is 4.
    #[serde(default = "max_concurrent_fetches")]
    pub max_concurrent_fetches: u16,
    /// Optional browser name (e.g. "auto", "firefox", "chrome", "chrome:Profile 1")
    /// to extract YouTube Music cookies from automatically on startup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_cookies: Option<String>,
    /// Maximum on-disk audio cache size in megabytes (0 = unlimited).
    #[serde(default)]
    #[allow(dead_code)]
    pub max_cache_size_mb: u64,
    /// Whether to restore the last session's queue and playback state on startup.
    #[serde(default)]
    #[allow(dead_code)]
    pub resume_last_session: bool,
    /// Whether to automatically enqueue related tracks when the queue ends.
    #[serde(default)]
    #[allow(dead_code)]
    pub autoplay: bool,
    /// Whether local remote control (IPC) is enabled.
    #[serde(default = "default_true")]
    #[allow(dead_code)]
    pub remote_control: bool,
}

impl GlobalConfig {
    /// `max_concurrent_fetches`, with 0 falling back to the default.
    pub fn fetch_limit(&self) -> usize {
        match self.max_concurrent_fetches {
            0 => max_concurrent_fetches() as usize,
            n => n as usize,
        }
    }
}

// Written by hand so a freshly generated config.toml gets 4 parallel downloads.
// A derived Default would write 0, which disables the download queue.
impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            parallel_downloads: parallel_downloads(),
            downloader: DownloaderConfig::default(),
            max_concurrent_fetches: max_concurrent_fetches(),
            auto_cookies: None,
            max_cache_size_mb: 0,
            resume_last_session: false,
            autoplay: false,
            remote_control: default_true(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ThemePreset {
    /// Uses the explicit `gauge_*_style` / `text_*_style` fields verbatim.
    #[default]
    Default,
    /// Uses `Color::Reset` for standard text so both light and dark terminals stay crisp.
    Adaptive,
    /// Bright, high-contrast foregrounds paired with bold emphasis.
    HighContrast,
    /// Dark-on-light readable palette for light terminal backgrounds.
    Light,
    /// Okabe-Ito colorblind-safe RGB palette with bold/underline cues.
    Colorblind,
    /// Monochrome style using only text modifiers (`BOLD`, `DIM`, `UNDERLINED`, `REVERSED`).
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub struct ResolvedTheme {
    pub gauge_playing: Style,
    pub gauge_paused: Style,
    pub gauge_nomusic: Style,
    pub text_playing: Style,
    pub text_paused: Style,
    pub text_next: Style,
    pub text_waiting: Style,
    pub text_downloading: Style,
    pub text_error: Style,
    pub text_searching: Style,
    pub footer: Style,
    pub toast: Style,
    pub modal_border: Style,
}

#[derive(Debug, Deserialize, Serialize)]
#[non_exhaustive]
pub struct MusicPlayerConfig {
    /// Initial volume of the player, in percent.
    /// Default value is 50, clamped at 100.
    #[serde(default = "default_volume")]
    pub initial_volume: u8,
    #[serde(default = "default_true")]
    pub dbus: bool,
    #[serde(default = "default_true")]
    pub hide_channels_on_homepage: bool,
    #[serde(default = "default_false")]
    pub hide_albums_on_homepage: bool,
    #[serde(default = "enable_volume_slider")]
    pub volume_slider: bool,
    /// Whether to shuffle playlists before playing
    #[serde(default)]
    pub shuffle: bool,
    /// Built-in accessible theme preset (`default`, `adaptive`, `high-contrast`,
    /// `light`, `colorblind`, `mono`).
    #[serde(default)]
    pub theme: ThemePreset,
    /// Use pure ASCII status indicators instead of Unicode glyphs.
    #[serde(default)]
    #[allow(dead_code)]
    pub ascii_icons: bool,
    /// Display concise keybinding hints in the footer bar.
    #[serde(default = "default_true")]
    #[allow(dead_code)]
    pub show_footer_hints: bool,
    /// Update the terminal window title with the currently playing track.
    #[serde(default = "default_true")]
    #[allow(dead_code)]
    pub terminal_title: bool,
    #[serde(default = "default_paused_style", with = "StyleDef")]
    pub gauge_paused_style: Style,
    #[serde(default = "default_playing_style", with = "StyleDef")]
    pub gauge_playing_style: Style,
    #[serde(default = "default_nomusic_style", with = "StyleDef")]
    pub gauge_nomusic_style: Style,
    #[serde(default = "default_paused_style", with = "StyleDef")]
    pub text_paused_style: Style,
    #[serde(default = "default_playing_style", with = "StyleDef")]
    pub text_playing_style: Style,
    #[serde(default = "default_nomusic_style", with = "StyleDef")]
    pub text_next_style: Style,
    #[serde(default = "default_nomusic_style", with = "StyleDef")]
    pub text_waiting_style: Style,
    #[serde(default = "default_downloading_style", with = "StyleDef")]
    pub text_downloading_style: Style,
    #[serde(default = "default_error_style", with = "StyleDef")]
    pub text_error_style: Style,
    #[serde(default = "default_searching_style", with = "StyleDef")]
    pub text_searching_style: Style,
}

impl MusicPlayerConfig {
    /// Returns true if color output should be suppressed because either `NO_COLOR`
    /// is set to a non-empty value or the `mono` theme preset is selected.
    pub fn no_color_active(&self) -> bool {
        no_color_env_active() || matches!(self.theme, ThemePreset::Mono)
    }

    /// Computes the active [`ResolvedTheme`], honoring `NO_COLOR` and [`ThemePreset`].
    pub fn resolved_styles(&self) -> ResolvedTheme {
        if self.no_color_active() {
            return mono_theme();
        }
        match self.theme {
            ThemePreset::Default => ResolvedTheme {
                gauge_playing: self.gauge_playing_style,
                gauge_paused: self.gauge_paused_style,
                gauge_nomusic: self.gauge_nomusic_style,
                text_playing: self.text_playing_style,
                text_paused: self.text_paused_style,
                text_next: self.text_next_style,
                text_waiting: self.text_waiting_style,
                text_downloading: self.text_downloading_style,
                text_error: self.text_error_style,
                text_searching: self.text_searching_style,
                footer: Style::default()
                    .fg(Color::Reset)
                    .add_modifier(Modifier::DIM),
                toast: Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
                modal_border: Style::default().fg(Color::Cyan),
            },
            ThemePreset::Adaptive => ResolvedTheme {
                gauge_playing: Style::default().fg(Color::Green),
                gauge_paused: Style::default().fg(Color::Yellow),
                gauge_nomusic: Style::default().fg(Color::Reset),
                text_playing: Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
                text_paused: Style::default().fg(Color::Yellow),
                text_next: Style::default().fg(Color::Reset),
                text_waiting: Style::default()
                    .fg(Color::Reset)
                    .add_modifier(Modifier::DIM),
                text_downloading: Style::default().fg(Color::Cyan),
                text_error: Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
                text_searching: Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
                footer: Style::default()
                    .fg(Color::Reset)
                    .add_modifier(Modifier::DIM),
                toast: Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
                modal_border: Style::default().fg(Color::Cyan),
            },
            ThemePreset::HighContrast => ResolvedTheme {
                gauge_playing: Style::default()
                    .fg(Color::LightGreen)
                    .add_modifier(Modifier::BOLD),
                gauge_paused: Style::default()
                    .fg(Color::LightYellow)
                    .add_modifier(Modifier::BOLD),
                gauge_nomusic: Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
                text_playing: Style::default()
                    .fg(Color::LightGreen)
                    .add_modifier(Modifier::BOLD),
                text_paused: Style::default()
                    .fg(Color::LightYellow)
                    .add_modifier(Modifier::BOLD),
                text_next: Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
                text_waiting: Style::default()
                    .fg(Color::Gray)
                    .add_modifier(Modifier::BOLD),
                text_downloading: Style::default()
                    .fg(Color::LightCyan)
                    .add_modifier(Modifier::BOLD),
                text_error: Style::default()
                    .fg(Color::LightRed)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                text_searching: Style::default()
                    .fg(Color::LightCyan)
                    .add_modifier(Modifier::BOLD),
                footer: Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
                toast: Style::default()
                    .fg(Color::LightYellow)
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED),
                modal_border: Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            },
            ThemePreset::Light => ResolvedTheme {
                gauge_playing: Style::default().fg(Color::Green),
                gauge_paused: Style::default().fg(Color::Magenta),
                gauge_nomusic: Style::default().fg(Color::Black),
                text_playing: Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
                text_paused: Style::default()
                    .fg(Color::Magenta)
                    .add_modifier(Modifier::BOLD),
                text_next: Style::default().fg(Color::Black),
                text_waiting: Style::default().fg(Color::DarkGray),
                text_downloading: Style::default().fg(Color::Blue),
                text_error: Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
                text_searching: Style::default()
                    .fg(Color::Blue)
                    .add_modifier(Modifier::BOLD),
                footer: Style::default().fg(Color::DarkGray),
                toast: Style::default()
                    .fg(Color::Blue)
                    .add_modifier(Modifier::BOLD),
                modal_border: Style::default().fg(Color::Blue),
            },
            ThemePreset::Colorblind => {
                // Okabe-Ito colorblind-safe palette paired with bold/underline cues
                const SKY_BLUE: Color = Color::Rgb(86, 180, 233);
                const ORANGE: Color = Color::Rgb(230, 159, 0);
                const BLUISH_GREEN: Color = Color::Rgb(0, 158, 115);
                const VERMILION: Color = Color::Rgb(213, 94, 0);
                const REDDISH_PURPLE: Color = Color::Rgb(204, 121, 167);

                ResolvedTheme {
                    gauge_playing: Style::default()
                        .fg(BLUISH_GREEN)
                        .add_modifier(Modifier::BOLD),
                    gauge_paused: Style::default().fg(ORANGE),
                    gauge_nomusic: Style::default().fg(Color::Reset),
                    text_playing: Style::default()
                        .fg(BLUISH_GREEN)
                        .add_modifier(Modifier::BOLD),
                    text_paused: Style::default()
                        .fg(ORANGE)
                        .add_modifier(Modifier::UNDERLINED),
                    text_next: Style::default().fg(Color::Reset),
                    text_waiting: Style::default()
                        .fg(Color::Reset)
                        .add_modifier(Modifier::DIM),
                    text_downloading: Style::default().fg(SKY_BLUE),
                    text_error: Style::default()
                        .fg(VERMILION)
                        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                    text_searching: Style::default()
                        .fg(REDDISH_PURPLE)
                        .add_modifier(Modifier::BOLD),
                    footer: Style::default()
                        .fg(Color::Reset)
                        .add_modifier(Modifier::DIM),
                    toast: Style::default().fg(SKY_BLUE).add_modifier(Modifier::BOLD),
                    modal_border: Style::default().fg(SKY_BLUE),
                }
            }
            ThemePreset::Mono => mono_theme(),
        }
    }
}

fn mono_theme() -> ResolvedTheme {
    ResolvedTheme {
        gauge_playing: Style::default().add_modifier(Modifier::BOLD),
        gauge_paused: Style::default().add_modifier(Modifier::DIM),
        gauge_nomusic: Style::default(),
        text_playing: Style::default().add_modifier(Modifier::BOLD),
        text_paused: Style::default().add_modifier(Modifier::UNDERLINED),
        text_next: Style::default(),
        text_waiting: Style::default().add_modifier(Modifier::DIM),
        text_downloading: Style::default().add_modifier(Modifier::UNDERLINED),
        text_error: Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED),
        text_searching: Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
        footer: Style::default().add_modifier(Modifier::DIM),
        toast: Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED),
        modal_border: Style::default().add_modifier(Modifier::BOLD),
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(remote = "Style")]
struct StyleDef {
    #[serde(default)]
    fg: Option<Color>,
    #[serde(default)]
    bg: Option<Color>,
    #[serde(default = "Modifier::empty")]
    add_modifier: Modifier,
    #[serde(default = "Modifier::empty")]
    sub_modifier: Modifier,
    #[serde(default)]
    underline_color: Option<Color>,
}

impl Default for MusicPlayerConfig {
    fn default() -> Self {
        Self {
            hide_albums_on_homepage: default_false(),
            hide_channels_on_homepage: default_true(),
            dbus: default_true(),
            initial_volume: default_volume(),
            shuffle: Default::default(),
            theme: ThemePreset::default(),
            ascii_icons: false,
            show_footer_hints: default_true(),
            terminal_title: default_true(),
            gauge_paused_style: default_paused_style(),
            gauge_playing_style: default_playing_style(),
            gauge_nomusic_style: default_nomusic_style(),
            text_paused_style: default_paused_style(),
            text_playing_style: default_playing_style(),
            text_next_style: default_nomusic_style(),
            text_waiting_style: default_nomusic_style(),
            text_error_style: default_error_style(),
            text_searching_style: default_searching_style(),
            text_downloading_style: default_downloading_style(),
            volume_slider: enable_volume_slider(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum KeyAction {
    PlayPause,
    Search,
    Shuffle,
    Repeat,
    Mute,
    Autoplay,
    StartRadio,
    Lyrics,
    AudioDevice,
    Like,
    Dislike,
    AddToPlaylist,
    RemoveFromQueue,
    DeleteFromCache,
    ClearQueue,
    RetryFailed,
    Help,
    Quit,
    Filter,
    VolumeUp,
    VolumeDown,
    MoveUp,
    MoveDown,
    PinPlaylist,
    InspectPlaylist,
    QueueNext,
    QueueAppend,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
#[non_exhaustive]
#[allow(dead_code)]
pub struct KeyBindingsConfig {
    pub play_pause: String,
    pub search: String,
    pub shuffle: String,
    pub repeat: String,
    pub mute: String,
    pub autoplay: String,
    pub start_radio: String,
    pub lyrics: String,
    pub audio_device: String,
    pub like: String,
    pub dislike: String,
    pub add_to_playlist: String,
    pub remove_from_queue: String,
    pub delete_from_cache: String,
    pub clear_queue: String,
    pub retry_failed: String,
    pub help: String,
    pub quit: String,
    pub filter: String,
    pub volume_up: String,
    pub volume_down: String,
    pub move_up: String,
    pub move_down: String,
    pub pin_playlist: String,
    pub inspect_playlist: String,
    pub queue_next: String,
    pub queue_append: String,
}

impl Default for KeyBindingsConfig {
    fn default() -> Self {
        Self {
            play_pause: "space".to_string(),
            search: "f".to_string(),
            shuffle: "s".to_string(),
            repeat: "R".to_string(),
            mute: "m".to_string(),
            autoplay: "A".to_string(),
            start_radio: "w".to_string(),
            lyrics: "y".to_string(),
            audio_device: "o".to_string(),
            like: "u".to_string(),
            dislike: "x".to_string(),
            add_to_playlist: "P".to_string(),
            remove_from_queue: "r".to_string(),
            delete_from_cache: "D".to_string(),
            clear_queue: "C".to_string(),
            retry_failed: "F5".to_string(),
            help: "?".to_string(),
            quit: "q".to_string(),
            filter: "/".to_string(),
            volume_up: "+".to_string(),
            volume_down: "-".to_string(),
            move_up: "K".to_string(),
            move_down: "J".to_string(),
            pin_playlist: "p".to_string(),
            inspect_playlist: "i".to_string(),
            queue_next: "n".to_string(),
            queue_append: "a".to_string(),
        }
    }
}

#[allow(dead_code)]
impl KeyBindingsConfig {
    /// Returns the configured human-readable keybinding label for `action`.
    pub fn label(&self, action: KeyAction) -> &str {
        match action {
            KeyAction::PlayPause => &self.play_pause,
            KeyAction::Search => &self.search,
            KeyAction::Shuffle => &self.shuffle,
            KeyAction::Repeat => &self.repeat,
            KeyAction::Mute => &self.mute,
            KeyAction::Autoplay => &self.autoplay,
            KeyAction::StartRadio => &self.start_radio,
            KeyAction::Lyrics => &self.lyrics,
            KeyAction::AudioDevice => &self.audio_device,
            KeyAction::Like => &self.like,
            KeyAction::Dislike => &self.dislike,
            KeyAction::AddToPlaylist => &self.add_to_playlist,
            KeyAction::RemoveFromQueue => &self.remove_from_queue,
            KeyAction::DeleteFromCache => &self.delete_from_cache,
            KeyAction::ClearQueue => &self.clear_queue,
            KeyAction::RetryFailed => &self.retry_failed,
            KeyAction::Help => &self.help,
            KeyAction::Quit => &self.quit,
            KeyAction::Filter => &self.filter,
            KeyAction::VolumeUp => &self.volume_up,
            KeyAction::VolumeDown => &self.volume_down,
            KeyAction::MoveUp => &self.move_up,
            KeyAction::MoveDown => &self.move_down,
            KeyAction::PinPlaylist => &self.pin_playlist,
            KeyAction::InspectPlaylist => &self.inspect_playlist,
            KeyAction::QueueNext => &self.queue_next,
            KeyAction::QueueAppend => &self.queue_append,
        }
    }

    /// Returns true if `key` triggers `action` according to this keybinding config
    /// (including standard ergonomic aliases like `=` for `+` volume up, `Delete` for
    /// removing from queue, and `Shift+Up`/`Shift+Down` for reordering).
    pub fn matches(&self, action: KeyAction, key: KeyEvent) -> bool {
        let spec = self.label(action);
        if matches_key_spec(spec, key) {
            return true;
        }
        match action {
            KeyAction::VolumeUp if spec.trim() == "+" => matches_key_spec("=", key),
            KeyAction::RemoveFromQueue => matches_key_spec("delete", key),
            KeyAction::MoveUp => matches_key_spec("shift+up", key),
            KeyAction::MoveDown => matches_key_spec("shift+down", key),
            _ => false,
        }
    }
}

#[allow(dead_code)]
fn matches_key_spec(raw_spec: &str, key: KeyEvent) -> bool {
    let spec = if raw_spec == " " {
        "space"
    } else {
        raw_spec.trim()
    };
    if spec.is_empty() {
        return false;
    }

    let mut rest = spec;
    let mut req_ctrl = false;
    let mut req_alt = false;
    let mut req_shift = false;

    loop {
        let lower = rest.to_ascii_lowercase();
        if lower.starts_with("ctrl+") && rest.len() > 5 {
            req_ctrl = true;
            rest = &rest[5..];
        } else if lower.starts_with("control+") && rest.len() > 8 {
            req_ctrl = true;
            rest = &rest[8..];
        } else if lower.starts_with("shift+") && rest.len() > 6 {
            req_shift = true;
            rest = &rest[6..];
        } else if lower.starts_with("alt+") && rest.len() > 4 {
            req_alt = true;
            rest = &rest[4..];
        } else {
            break;
        }
    }

    let has_ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let has_alt = key.modifiers.contains(KeyModifiers::ALT);
    let has_shift = key.modifiers.contains(KeyModifiers::SHIFT);

    if has_ctrl != req_ctrl || has_alt != req_alt {
        return false;
    }

    let lower = rest.to_ascii_lowercase();
    match lower.as_str() {
        "space" => return key.code == KeyCode::Char(' ') && has_shift == req_shift,
        "enter" | "return" => return key.code == KeyCode::Enter && has_shift == req_shift,
        "esc" | "escape" => return key.code == KeyCode::Esc && has_shift == req_shift,
        "tab" => {
            return if req_shift {
                key.code == KeyCode::BackTab || (key.code == KeyCode::Tab && has_shift)
            } else {
                key.code == KeyCode::Tab && !has_shift
            };
        }
        "backtab" => return key.code == KeyCode::BackTab,
        "delete" | "del" => return key.code == KeyCode::Delete && has_shift == req_shift,
        "backspace" | "bs" => return key.code == KeyCode::Backspace && has_shift == req_shift,
        "up" => return key.code == KeyCode::Up && has_shift == req_shift,
        "down" => return key.code == KeyCode::Down && has_shift == req_shift,
        "left" => return key.code == KeyCode::Left && has_shift == req_shift,
        "right" => return key.code == KeyCode::Right && has_shift == req_shift,
        "home" => return key.code == KeyCode::Home && has_shift == req_shift,
        "end" => return key.code == KeyCode::End && has_shift == req_shift,
        "pageup" | "pgup" => return key.code == KeyCode::PageUp && has_shift == req_shift,
        "pagedown" | "pgdn" => return key.code == KeyCode::PageDown && has_shift == req_shift,
        "insert" | "ins" => return key.code == KeyCode::Insert && has_shift == req_shift,
        _ => {}
    }

    if let Some(num_str) = lower.strip_prefix('f') {
        if let Ok(n) = num_str.parse::<u8>() {
            if (1..=12).contains(&n) {
                return key.code == KeyCode::F(n) && has_shift == req_shift;
            }
        }
    }

    let mut chars = rest.chars();
    let (Some(target), None) = (chars.next(), chars.next()) else {
        return false;
    };

    let KeyCode::Char(actual) = key.code else {
        return false;
    };

    if target.is_alphabetic() {
        let want_upper = req_shift || target.is_uppercase();
        if req_ctrl || req_alt {
            if want_upper {
                actual.eq_ignore_ascii_case(&target) && (has_shift || actual.is_uppercase())
            } else {
                actual.eq_ignore_ascii_case(&target) && !has_shift
            }
        } else if want_upper {
            let target_upper = target.to_uppercase().next().unwrap_or(target);
            let target_lower = target.to_lowercase().next().unwrap_or(target);
            actual == target_upper || (actual == target_lower && has_shift)
        } else {
            actual == target && !has_shift
        }
    } else if req_shift {
        actual == target && has_shift
    } else {
        actual == target
    }
}

fn default_searching_style() -> Style {
    Style::default().fg(Color::LightCyan)
}

fn default_error_style() -> Style {
    Style::default().fg(Color::Red)
}

pub const DEFAULT_PARALLEL_DOWNLOADS: u16 = 4;

fn parallel_downloads() -> u16 {
    DEFAULT_PARALLEL_DOWNLOADS
}

fn max_concurrent_fetches() -> u16 {
    4
}

fn default_false() -> bool {
    false
}

fn default_true() -> bool {
    true
}

fn enable_volume_slider() -> bool {
    true
}

fn default_paused_style() -> Style {
    Style::default().fg(Color::Yellow)
}

fn default_playing_style() -> Style {
    Style::default().fg(Color::Green)
}

fn default_nomusic_style() -> Style {
    Style::default().fg(Color::White)
}

fn default_downloading_style() -> Style {
    Style::default().fg(Color::Blue)
}

fn default_volume() -> u8 {
    50
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[non_exhaustive]
pub struct PlaylistConfig {}

#[derive(Debug, Default, Deserialize, Serialize)]
#[non_exhaustive]
pub struct SearchConfig {}

#[allow(unused)]
#[derive(Debug, Default, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Config {
    #[serde(default)]
    pub global: GlobalConfig,
    #[serde(default)]
    pub player: MusicPlayerConfig,
    #[serde(default)]
    pub playlist: PlaylistConfig,
    #[serde(default)]
    pub search: SearchConfig,
    #[serde(default)]
    pub keybindings: KeyBindingsConfig,
}

impl Config {
    pub fn new() -> Self {
        let opt = || {
            let project_dirs = get_project_dirs()?;
            let config_path = project_dirs.config_dir().join("config.toml");
            config_path
                .parent()
                .map(|p| std::fs::create_dir_all(p).ok());
            info!("Loading config from {:?}", config_path);
            if !config_path.exists() {
                let default_config = Self::default();
                std::fs::write(
                    project_dirs.config_dir().join("config.toml"),
                    toml::to_string_pretty(&default_config).ok()?,
                )
                .ok()?;
                return Some(default_config);
            }
            let config_string = match std::fs::read_to_string(&config_path) {
                Ok(content) => content,
                Err(err) => {
                    warn!("Failed to read config from {:?}: {}", config_path, err);
                    return None;
                }
            };
            let config = match toml::from_str::<Self>(&config_string) {
                Ok(parsed) => parsed,
                Err(err) => {
                    warn!(
                        "Failed to parse config at {:?}: {}; falling back to defaults",
                        config_path, err
                    );
                    return None;
                }
            };
            if let Ok(serialized) = toml::to_string_pretty(&config) {
                let _ = std::fs::write(
                    project_dirs.config_dir().join("config.applied.toml"),
                    serialized,
                );
            }
            Some(config)
        };
        opt().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::test_support::with_no_color_env;

    #[test]
    fn default_config_enables_parallel_downloads() {
        let cfg = Config::default();
        assert_eq!(cfg.global.parallel_downloads, 4);
        assert_eq!(cfg.global.max_concurrent_fetches, 4);
        assert_eq!(cfg.global.auto_cookies, None);
        assert_eq!(cfg.global.max_cache_size_mb, 0);
        assert!(!cfg.global.resume_last_session);
        assert!(!cfg.global.autoplay);
        assert!(cfg.global.remote_control);
        assert_eq!(cfg.player.theme, ThemePreset::Default);
        assert!(!cfg.player.ascii_icons);
        assert!(cfg.player.show_footer_hints);
        assert!(cfg.player.terminal_title);
    }

    #[test]
    fn generated_config_file_keeps_parallel_downloads() {
        let written = toml::to_string_pretty(&Config::default()).unwrap();
        let read = toml::from_str::<Config>(&written).unwrap();
        assert_eq!(read.global.parallel_downloads, 4);
        assert_eq!(read.global.max_concurrent_fetches, 4);
        assert_eq!(read.global.auto_cookies, None);
        assert_eq!(read.global.max_cache_size_mb, 0);
        assert!(!read.global.resume_last_session);
        assert!(!read.global.autoplay);
        assert!(read.global.remote_control);
        assert_eq!(read.player.theme, ThemePreset::Default);
        assert!(!read.player.ascii_icons);
        assert!(read.player.show_footer_hints);
        assert!(read.player.terminal_title);
        assert_eq!(read.keybindings, KeyBindingsConfig::default());
    }

    #[test]
    fn config_round_trips_auto_cookies() {
        let mut cfg = Config::default();
        cfg.global.auto_cookies = Some("firefox".to_string());
        let written = toml::to_string_pretty(&cfg).unwrap();
        let read = toml::from_str::<Config>(&written).unwrap();
        assert_eq!(read.global.auto_cookies.as_deref(), Some("firefox"));
    }

    #[test]
    fn legacy_config_toml_deserializes_with_defaults() {
        let legacy_toml = r##"
[global]
parallel_downloads = 6
downloader = "ytdlp"
max_concurrent_fetches = 8

[player]
initial_volume = 75
dbus = false
hide_channels_on_homepage = false
hide_albums_on_homepage = true
volume_slider = false
shuffle = true

[player.text_playing_style]
fg = "#123456"
"##;
        let cfg = toml::from_str::<Config>(legacy_toml).unwrap();
        assert_eq!(cfg.global.parallel_downloads, 6);
        assert_eq!(cfg.global.max_concurrent_fetches, 8);
        assert_eq!(cfg.global.max_cache_size_mb, 0);
        assert!(!cfg.global.resume_last_session);
        assert!(!cfg.global.autoplay);
        assert!(cfg.global.remote_control);

        assert_eq!(cfg.player.initial_volume, 75);
        assert!(!cfg.player.dbus);
        assert!(cfg.player.shuffle);
        assert_eq!(cfg.player.theme, ThemePreset::Default);
        assert!(!cfg.player.ascii_icons);
        assert!(cfg.player.show_footer_hints);
        assert!(cfg.player.terminal_title);
        assert_eq!(
            cfg.player.text_playing_style.fg,
            Some(Color::Rgb(0x12, 0x34, 0x56))
        );
        assert_eq!(cfg.keybindings, KeyBindingsConfig::default());
    }

    #[test]
    fn partial_keybindings_table_keeps_other_defaults() {
        let partial = r#"
[keybindings]
quit = "ctrl+q"
help = "F1"
"#;
        let cfg = toml::from_str::<Config>(partial).unwrap();
        assert_eq!(cfg.keybindings.quit, "ctrl+q");
        assert_eq!(cfg.keybindings.help, "F1");
        assert_eq!(cfg.keybindings.play_pause, "space");
        assert_eq!(cfg.keybindings.repeat, "R");
        assert_eq!(cfg.keybindings.retry_failed, "F5");
    }

    fn assert_no_colors(theme: &ResolvedTheme) {
        for style in [
            theme.gauge_playing,
            theme.gauge_paused,
            theme.gauge_nomusic,
            theme.text_playing,
            theme.text_paused,
            theme.text_next,
            theme.text_waiting,
            theme.text_downloading,
            theme.text_error,
            theme.text_searching,
            theme.footer,
            theme.toast,
            theme.modal_border,
        ] {
            assert_eq!(style.fg, None, "expected fg stripped in mono/NO_COLOR");
            assert_eq!(style.bg, None, "expected bg stripped in mono/NO_COLOR");
            assert_eq!(
                style.underline_color, None,
                "expected underline_color stripped in mono/NO_COLOR"
            );
        }
    }

    #[test]
    fn theme_presets_and_mono_strip_colors() {
        with_no_color_env(None, || {
            // Default preserves custom user style verbatim
            let mut player = MusicPlayerConfig {
                text_playing_style: Style::default().fg(Color::Rgb(10, 20, 30)),
                ..Default::default()
            };
            let default_resolved = player.resolved_styles();
            assert_eq!(
                default_resolved.text_playing.fg,
                Some(Color::Rgb(10, 20, 30))
            );
            assert!(!player.no_color_active());

            // Adaptive uses Color::Reset for standard text
            player.theme = ThemePreset::Adaptive;
            let adaptive = player.resolved_styles();
            assert_eq!(adaptive.text_next.fg, Some(Color::Reset));
            assert_eq!(adaptive.gauge_nomusic.fg, Some(Color::Reset));
            assert_eq!(adaptive.text_playing.fg, Some(Color::Green));
            assert_eq!(adaptive.text_error.fg, Some(Color::Red));

            // HighContrast uses bright foregrounds + BOLD
            player.theme = ThemePreset::HighContrast;
            let hc = player.resolved_styles();
            assert_eq!(hc.text_playing.fg, Some(Color::LightGreen));
            assert!(hc.text_playing.add_modifier.contains(Modifier::BOLD));
            assert!(hc.text_next.add_modifier.contains(Modifier::BOLD));

            // Light uses dark-on-light palette
            player.theme = ThemePreset::Light;
            let light = player.resolved_styles();
            assert_eq!(light.text_next.fg, Some(Color::Black));
            assert_eq!(light.text_downloading.fg, Some(Color::Blue));
            assert_eq!(light.text_waiting.fg, Some(Color::DarkGray));
            assert_eq!(light.text_paused.fg, Some(Color::Magenta));
            assert_eq!(light.text_error.fg, Some(Color::Red));
            assert_eq!(light.text_playing.fg, Some(Color::Green));

            // Colorblind uses Okabe-Ito RGB colors + bold/underline cues
            player.theme = ThemePreset::Colorblind;
            let cb = player.resolved_styles();
            assert!(matches!(cb.text_playing.fg, Some(Color::Rgb(_, _, _))));
            assert!(cb.text_playing.add_modifier.contains(Modifier::BOLD));
            assert!(cb.text_paused.add_modifier.contains(Modifier::UNDERLINED));
            assert!(cb.text_error.add_modifier.contains(Modifier::UNDERLINED));

            // Mono strips all colors and keeps modifiers
            player.theme = ThemePreset::Mono;
            assert!(player.no_color_active());
            let mono = player.resolved_styles();
            assert_no_colors(&mono);
            assert!(mono.text_playing.add_modifier.contains(Modifier::BOLD));
            assert!(mono.text_waiting.add_modifier.contains(Modifier::DIM));
            assert!(mono.text_paused.add_modifier.contains(Modifier::UNDERLINED));
            assert!(mono.text_error.add_modifier.contains(Modifier::REVERSED));
        });

        // NO_COLOR env overrides even non-Mono presets
        with_no_color_env(Some("1"), || {
            let player = MusicPlayerConfig {
                theme: ThemePreset::HighContrast,
                ..Default::default()
            };
            assert!(player.no_color_active());
            let resolved = player.resolved_styles();
            assert_no_colors(&resolved);
        });
    }

    #[test]
    fn theme_preset_kebab_case_serde() {
        let cases = [
            ("default", ThemePreset::Default),
            ("adaptive", ThemePreset::Adaptive),
            ("high-contrast", ThemePreset::HighContrast),
            ("light", ThemePreset::Light),
            ("colorblind", ThemePreset::Colorblind),
            ("mono", ThemePreset::Mono),
        ];
        for (name, expected) in cases {
            let toml_str = format!("[player]\ntheme = \"{name}\"\n");
            let parsed = toml::from_str::<Config>(&toml_str).unwrap();
            assert_eq!(parsed.player.theme, expected);
        }
    }

    #[test]
    fn keybindings_matches_lowercase_uppercase_special_and_modifiers() {
        let kb = KeyBindingsConfig::default();

        // Labels match defaults
        assert_eq!(kb.label(KeyAction::PlayPause), "space");
        assert_eq!(kb.label(KeyAction::RetryFailed), "F5");
        assert_eq!(kb.label(KeyAction::Help), "?");
        assert_eq!(kb.label(KeyAction::DeleteFromCache), "D");

        // Lowercase
        assert!(kb.matches(
            KeyAction::Search,
            KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE)
        ));
        assert!(!kb.matches(
            KeyAction::Search,
            KeyEvent::new(KeyCode::Char('F'), KeyModifiers::SHIFT)
        ));
        assert!(!kb.matches(
            KeyAction::Search,
            KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL)
        ));

        // Uppercase / Shift ("R", "D")
        assert!(kb.matches(
            KeyAction::Repeat,
            KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT)
        ));
        assert!(kb.matches(
            KeyAction::Repeat,
            KeyEvent::new(KeyCode::Char('R'), KeyModifiers::NONE)
        ));
        assert!(kb.matches(
            KeyAction::Repeat,
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::SHIFT)
        ));
        assert!(!kb.matches(
            KeyAction::Repeat,
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE)
        ));
        assert!(kb.matches(
            KeyAction::RemoveFromQueue,
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE)
        ));
        assert!(!kb.matches(
            KeyAction::RemoveFromQueue,
            KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT)
        ));
        assert!(kb.matches(
            KeyAction::DeleteFromCache,
            KeyEvent::new(KeyCode::Char('D'), KeyModifiers::SHIFT)
        ));

        // Space
        assert!(kb.matches(
            KeyAction::PlayPause,
            KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE)
        ));
        assert!(!kb.matches(
            KeyAction::PlayPause,
            KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL)
        ));

        // Function key "F5"
        assert!(kb.matches(
            KeyAction::RetryFailed,
            KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE)
        ));
        assert!(!kb.matches(
            KeyAction::RetryFailed,
            KeyEvent::new(KeyCode::F(4), KeyModifiers::NONE)
        ));

        // Shifted punctuation "?"
        assert!(kb.matches(
            KeyAction::Help,
            KeyEvent::new(KeyCode::Char('?'), KeyModifiers::SHIFT)
        ));
        assert!(kb.matches(
            KeyAction::Help,
            KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE)
        ));
        assert!(!kb.matches(
            KeyAction::Help,
            KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE)
        ));

        // VolumeUp "+" also accepts "=" when volume_up == "+"
        assert!(kb.matches(
            KeyAction::VolumeUp,
            KeyEvent::new(KeyCode::Char('+'), KeyModifiers::SHIFT)
        ));
        assert!(kb.matches(
            KeyAction::VolumeUp,
            KeyEvent::new(KeyCode::Char('='), KeyModifiers::NONE)
        ));

        // RemoveFromQueue also accepts Delete
        assert!(kb.matches(
            KeyAction::RemoveFromQueue,
            KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE)
        ));

        // MoveUp / MoveDown accept K/J and Shift+Up / Shift+Down
        assert!(kb.matches(
            KeyAction::MoveUp,
            KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT)
        ));
        assert!(kb.matches(
            KeyAction::MoveUp,
            KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT)
        ));
        assert!(!kb.matches(
            KeyAction::MoveUp,
            KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)
        ));
        assert!(kb.matches(
            KeyAction::MoveDown,
            KeyEvent::new(KeyCode::Char('J'), KeyModifiers::SHIFT)
        ));
        assert!(kb.matches(
            KeyAction::MoveDown,
            KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT)
        ));

        // Custom ctrl+<c>, shift+<c>, and special named keys
        let custom = KeyBindingsConfig {
            quit: "ctrl+x".to_string(),
            repeat: "shift+r".to_string(),
            volume_up: "u".to_string(),
            play_pause: "enter".to_string(),
            help: "esc".to_string(),
            lyrics: "tab".to_string(),
            clear_queue: "backspace".to_string(),
            delete_from_cache: "delete".to_string(),
            retry_failed: "F12".to_string(),
            ..Default::default()
        };
        assert!(custom.matches(
            KeyAction::Quit,
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)
        ));
        assert!(!custom.matches(
            KeyAction::Quit,
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE)
        ));
        assert!(!custom.matches(
            KeyAction::Quit,
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT)
        ));
        assert!(custom.matches(
            KeyAction::Repeat,
            KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT)
        ));
        assert!(custom.matches(
            KeyAction::Repeat,
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::SHIFT)
        ));
        assert!(!custom.matches(
            KeyAction::Repeat,
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE)
        ));
        // "=" only aliases VolumeUp when volume_up == "+"
        assert!(!custom.matches(
            KeyAction::VolumeUp,
            KeyEvent::new(KeyCode::Char('='), KeyModifiers::NONE)
        ));
        assert!(custom.matches(
            KeyAction::PlayPause,
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
        ));
        assert!(custom.matches(
            KeyAction::Help,
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
        ));
        assert!(custom.matches(
            KeyAction::Lyrics,
            KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)
        ));
        assert!(custom.matches(
            KeyAction::ClearQueue,
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)
        ));
        assert!(custom.matches(
            KeyAction::DeleteFromCache,
            KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE)
        ));
        assert!(custom.matches(
            KeyAction::RetryFailed,
            KeyEvent::new(KeyCode::F(12), KeyModifiers::NONE)
        ));
    }
}
