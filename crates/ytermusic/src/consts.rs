use std::path::PathBuf;

use log::warn;
use once_cell::sync::Lazy;

use crate::{config, utils::get_project_dirs};

pub const HEADER_TUTORIAL: &str = r#"Easy setup (no DevTools required):
  Run `ytermusic --login` to extract cookies from your browser automatically.

Or configure manually via DevTools:
1. Open https://music.youtube.com in your browser and sign in
2. Open Developer Tools (F12) -> Network tab
3. Reload and select the request to `music.youtube.com`
4. Copy the `Cookie` request header
5. Paste into `headers.txt` as `Cookie: <cookie>` (or pass it to `ytermusic --login`)
6. Restart YTerMusic"#;

pub static CACHE_DIR: Lazy<PathBuf> = Lazy::new(|| {
    let pdir = get_project_dirs();
    if let Some(dir) = pdir {
        return dir.cache_dir().to_path_buf();
    };
    warn!("Failed to get cache dir! Defaulting to './data'");
    PathBuf::from("./data")
});

pub static CONFIG: Lazy<config::Config> = Lazy::new(config::Config::new);

pub const INTRODUCTION: &str = r#"Usage: ytermusic [options | ctl <command>]

YTerMusic is a TUI based YouTube Music Player that aims to be as fast and simple as possible.
Run `ytermusic --login` to sign in using your browser session without DevTools, or configure "headers.txt" manually.
More info at: https://github.com/xarusio/ytermusic

Options:
        -h or --help                  Show this menu
        ctl <command> [--json]        Control a running instance:
                                      play-pause, play, pause, next, prev, mute,
                                      shuffle, repeat, vol <+N|-N|0..100>, status
        --cache-status                Show cache disk usage, limits, and pinned playlists
        --login [window|paste|browser] Sign in via browser window, guided paste, or browser cookies
        --import-cookies <file>       Import cookies from a Netscape cookies.txt, cURL, or headers file
        --with-auto-cookies [browser] Load cookies directly from your browser on launch
        --files                       Show the location of the ytermusic files
        --fix-db                      Fix the database in cache
        --clear-cache                 Erase all the files in cache

Default Shortcuts (customizable under [keybindings] in config.toml):
        Use your mouse to click in lists if your terminal has mouse support
        Space                     play / pause
        Enter                     play / select (i: inspect playlist, p: pin playlist offline)
        f / /                     search YouTube Music & cache / filter current list
        s / R / A                 toggle shuffle / cycle repeat (Off, All, One) / toggle autoplay
        + / - / m                 volume up / volume down / toggle mute
        Right / Left (> / <)      seek +5s / -5s (CTRL + Right/Left: next / previous track)
        Up / Down (k / j)         scroll up / down (PgUp/PgDn, Home/g, End/G)
        K / J (Shift + Up/Down)   move track up / down in queue
        n / a                     queue track next / append to queue
        r / D / C                 remove from queue / delete from cache / clear queue
        u / x / P                 like / dislike / add track to YouTube Music playlist
        w / y / o / F5            start radio / lyrics / audio output device / retry failed
        ? / ESC / q (CTRL + C/D)  help overlay / close or go back / quit
"#;
