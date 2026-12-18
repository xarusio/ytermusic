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

pub const INTRODUCTION: &str = r#"Usage: ytermusic [options]

YTerMusic is a TUI based Youtube Music Player that aims to be as fast and simple as possible.
Run `ytermusic --login` to sign in using your browser session without DevTools, or configure "headers.txt" manually.
More info at: https://github.com/ccgauche/ytermusic

Options:
        -h or --help                  Show this menu
        --login [browser]             Extract & save browser cookies (or import/paste interactively)
        --import-cookies <file>       Import cookies from a Netscape cookies.txt, cURL, or headers file
        --with-auto-cookies [browser] Load cookies directly from your browser on launch
        --files                       Show the location of the ytermusic files
        --fix-db                      Fix the database in cache
        --clear-cache                 Erase all the files in cache

Shortcuts:
        Use your mouse to click in lists if your terminal has mouse support
        Space                     play/pause
        Enter                     select a playlist or a music
        f                         search
        s                         shuffle
        r                         remove a music from the main playlist
        Arrow Right or >          skip 5 seconds
        Arrow Left or <           go back 5 seconds
        CTRL + Arrow Right (>)    go to the next song
        CTRL + Arrow Left  (<)    go to the previous song
        +                         volume up
        -                         volume down
        Arrow down                scroll down
        Arrow up                  scroll up
        ESC                       exit the current menu
        CTRL + C or CTRL + D      quit
"#;
