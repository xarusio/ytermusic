# YTerMusic

![YTeRMUSiC](./assets/banner/YTeRMUSiC.png "YTeRMUSiC")

YTerMusic is a TUI based Youtube Music Player that aims to be as fast and simple as possible.

## Screenshots
<p>
  <img
  src="./assets/screenshots/Choose-A-Playlist.png"
  alt="Choose a playlist"
  title="Choose a Playlist"
  />
  <img
  src="./assets/screenshots/Playlist-All.gif"
  alt="Playlist RGB"
  title="Playlist RGB"
  />
</p>


## Features and upcoming features

- Play your YouTube Music playlists, Library, and Supermix.
- Memory efficient (Around 20MB of RAM while fully loaded)
- Cache all downloads locally with configurable LRU disk limits and offline playlist pinning
- Work even without connection — offline playback fallback when cookies expire, with in-app re-login
- Automatic background download manager with `.part` streaming while downloading
- Daily-driver playback controls: non-destructive shuffle, repeat modes (Off / All / One), mute & hot-swappable audio output devices, session resume, queue editing (`n` next / `a` append / reorder / filter), Like/Dislike, Radio & Autoplay, Lyrics viewer, and Add-to-Playlist
- Accessible, keyboard-first UI: built-in theme presets (`adaptive`, `high-contrast`, `light`, `colorblind`, `mono`), `NO_COLOR` support, optional ASCII icons, `/` inline filtering, `?` help overlay, configurable keybindings, and `ytermusic ctl` CLI remote control
	### Check List 
	- [x] Playlist selector
	- [x] Error message display in the TUI
	- [x] Enable connection less music playing
	- [x] Cache limit to not exceed some given disk space
	- [x] A download limit to stop downloading after the queue is full
	- [x] Mouse support
	- [x] Search
	- [x] Custom theming (You can use hex! #05313d = ![05313d](./assets/hex/05313d.png "#05313d") )

## Install
> [!TIP]
> 3rd party AUR packages are available [here](https://aur.archlinux.org/packages?O=0&K=ytermusic).

- Download the latest version from [releases](https://github.com/xarusio/ytermusic/releases/latest).
	### Linux
	Install the following libraries: 
	```sh
	sudo apt install alsa-tools libasound2-dev libdbus-1-dev pkg-config
	```
- Use `cargo` to install the latest version
	```sh
	cargo install ytermusic --git https://github.com/xarusio/ytermusic
	```
## Setup

> [!NOTE]
> **Why browser cookies instead of Google OAuth 2.0?**
> Google disabled OAuth 2.0 Bearer tokens on YouTube Music's internal `WEB_REMIX` API endpoints (returning HTTP 400). Using your signed-in browser session gives full access to Home, Supermix, Liked Playlists, Library, Search, and Brand Accounts.

### Automatic Setup (Recommended — no DevTools required)

1. Run the interactive login wizard (do **not** run with `gsudo` / Admin):
   ```sh
   ytermusic --login
   ```
   Choosing **[1] Open a browser window to sign in** launches your installed Chrome, Edge, Brave, or Chromium in an isolated temporary profile, lets you sign in normally, reads the cookies automatically once YouTube Music loads, verifies them, and saves `headers.txt` with owner-only (`0600`) permissions. This works out of the box with Chrome/Edge on Windows even when App-Bound Encryption (`v20`) blocks offline cookie decryption.
2. Or extract directly from an existing browser profile (works great with Firefox, Linux, and macOS):
   ```sh
   ytermusic --login firefox
   ytermusic --login "chrome:Profile 1"
   # Or force the browser sign-in window directly:
   ytermusic --login window
   ```
3. Alternatively:
   - **Auto-load on every startup** via CLI flag or config:
     ```sh
     ytermusic --with-auto-cookies        # or --with-auto-cookies firefox
     ```
     Or set under `[global]` in `config.toml` (find the path with `ytermusic --files`):
     ```toml
     [global]
     auto_cookies = "auto" # or "firefox", "chrome", "brave", "chrome:Profile 1", etc.
     ```
   - **Import from a `cookies.txt` / cURL / headers file**:
     ```sh
     ytermusic --import-cookies path/to/cookies.txt
     ```
4. If you launch `ytermusic` with no credentials configured, it will walk you through signing in right away.

<details>
<summary>Manual Setup (DevTools fallback)</summary>

> [!IMPORTANT] 
> If you're using Firefox enable the "Raw" switch so the cookie isn't mangled.
> ![Firefox Raw Switch](./assets/screenshots/Firefox-Raw-Switch.png "Firefox Raw Switch")

- Give `ytermusic` authentication to your account, by copying out the headers
	1. Open the https://music.youtube.com website in your browser
	2. Open the developer tools (<kbd>F12</kbd> or <kbd>Fn</kbd> + <kbd>F12</kbd>)
	3. Go to the Network tab
	4. Find the request to the `music.youtube.com` document `/` page
	5. Copy the `Cookie` header from the associated request (or use *Copy as cURL* and paste it into `ytermusic --login`)
	6. Create a `headers.txt` file in one of the checked [paths](https://docs.rs/directories/latest/directories/struct.ProjectDirs.html#method.config_dir) (`ytermusic --files` prints the exact path).
	7. Create an entry like this:
	```
	Cookie: <cookie>
	User-Agent: Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/110.0.0.0 Safari/537.36
	```
- Then you can start `ytermusic`

</details>

### (Optional) Using a brand account
- If you use a second account for youtube music
  	1. Go to https://myaccount.google.com/
  	2. Switch to your brand account
  	3. Copy the number written in the url, after `\b\`
  	4. Paste it into a new `account_id.txt` file in the same folder as `headers.txt`
  	5. If playlists still don't load for your brand account, add the `X-Goog-AuthUser` header to `headers.txt` (usually `0` or `1`, found in the browser Network tab request headers):
  	   ```
  	   Cookie: <cookie>
  	   User-Agent: Mozilla/5.0 (X11; Linux x86_64) ...
  	   X-Goog-AuthUser: 1
  	   ```

## Building from source

- Clone the repository
- Install Rust via https://rustup.rs (stable toolchain)
- Run `cargo build --release`
- The executable is in `target/release/ytermusic.exe` or `target/release/ytermusic`

## Usage

All shortcuts below are customizable under `[keybindings]` in `config.toml` (press <kbd>?</kbd> anytime in the app for the quick reference):

- Use your mouse to <kbd>click</kbd> in lists if your terminal has mouse support
- <kbd>Space</kbd>: play / pause
- <kbd>Enter</kbd>: play / select (<kbd>i</kbd>: inspect playlist, <kbd>p</kbd>: pin playlist offline)
- <kbd>f</kbd> / <kbd>/</kbd>: search YouTube Music & cache / filter current list
- <kbd>s</kbd> / <kbd>R</kbd> / <kbd>A</kbd>: toggle non-destructive shuffle / cycle repeat (Off, All, One) / toggle autoplay radio
- <kbd>+</kbd> (or <kbd>=</kbd>) / <kbd>-</kbd> / <kbd>m</kbd>: volume up / volume down / toggle mute
- <kbd>Arrow Right</kbd> / <kbd>Arrow Left</kbd> (<kbd>\></kbd> / <kbd>\<</kbd>): seek +5s / -5s (<kbd>CTRL</kbd> + <kbd>Arrow Right</kbd>/<kbd>Arrow Left</kbd>: next / previous track)
- <kbd>Arrow Up</kbd> / <kbd>Arrow Down</kbd> (<kbd>k</kbd> / <kbd>j</kbd>): scroll up / down (<kbd>PageUp</kbd>/<kbd>PageDown</kbd>, <kbd>Home</kbd>/<kbd>g</kbd>, <kbd>End</kbd>/<kbd>G</kbd>)
- <kbd>K</kbd> / <kbd>J</kbd> (<kbd>Shift</kbd> + <kbd>Up</kbd>/<kbd>Down</kbd>): move track up / down in queue
- <kbd>n</kbd> / <kbd>a</kbd>: queue track next / append to queue (in Search: <kbd>Alt</kbd>+<kbd>n</kbd> / <kbd>Alt</kbd>+<kbd>a</kbd> or <kbd>CTRL</kbd>+<kbd>Enter</kbd>)
- <kbd>r</kbd> (<kbd>Delete</kbd>) / <kbd>D</kbd> / <kbd>C</kbd>: remove from queue (keeps cached file) / delete cached file from disk / clear queue
- <kbd>u</kbd> / <kbd>x</kbd> / <kbd>P</kbd>: like / dislike / add track to a YouTube Music playlist
- <kbd>w</kbd> / <kbd>y</kbd> / <kbd>o</kbd> / <kbd>F5</kbd>: start radio / view lyrics / switch audio output device / retry failed downloads
- <kbd>?</kbd> / <kbd>ESC</kbd> / <kbd>q</kbd> (<kbd>CTRL</kbd> + <kbd>C</kbd> or <kbd>CTRL</kbd> + <kbd>D</kbd>): help overlay / close or go back / quit

## Accessibility, Themes & Configuration

YTerMusic respects `NO_COLOR=1` automatically (switching to monochrome bold/dim/underline/reversed indicators), uses non-color text cues (`> ` focus prefix, `[PLAYING]`/`[PAUSED]`/`[BUFFERING]`/`[cached]`/`[online]`/`[PIN]`), and auto-hides the volume bar on narrow terminals (`< 55` columns).

Find your `config.toml` path with `ytermusic --files`. Existing configs remain 100% compatible; optional settings include:

```toml
[global]
max_cache_size_mb = 2048    # LRU cache disk limit in MB (0 = unlimited; pinned playlists are protected)
resume_last_session = false # true to auto-resume your previous queue and position on startup
autoplay = false            # automatically enqueue related radio tracks at end of queue
remote_control = true       # enable local `ytermusic ctl` remote control

[player]
# Presets: "default" (uses your custom styles), "adaptive", "high-contrast",
#          "light", "colorblind" (Okabe-Ito), "mono"
theme = "adaptive"
ascii_icons = false         # pure ASCII status indicators (>, ||, v, !)
show_footer_hints = true    # single-line keybinding & toast bar at the bottom
terminal_title = true       # update terminal window title with the active track

[keybindings]
# Override any action using key names like "space", "F5", "ctrl+x", or single chars:
play_pause = "space"
help = "?"
quit = "q"
```

## CLI Remote Control

Control a running YTerMusic instance from scripts, status bars, or global window-manager hotkeys (secured via loopback `127.0.0.1` + owner-only token):

```sh
ytermusic ctl status         # human-readable now-playing status
ytermusic ctl status --json  # JSON output for Waybar / Polybar / tmux / scripts
ytermusic ctl play-pause     # also: play, pause, next, prev, mute, shuffle, repeat
ytermusic ctl vol +5         # relative (+N / -N) or absolute (0..100) volume
ytermusic --cache-status     # inspect cache disk usage, limits, and pinned playlists
```

## How to fix common issues

If you have any issues start by running:
```sh
ytermusic --fix-db
```
This will try to fix any issues with the cache database.

If you still have issues, you can clear the cache by running:
```sh
ytermusic --clear-cache
```

If you need to report an issue or find the files related to ytermusic:
```sh
ytermusic --files
```

## Changelog

```
Beta b0.1.1f0.2
 - Added daily-driver playback features: non-destructive shuffle, repeat modes (Off / All / One), mute toggle (`m`), hot-swappable audio output device picker (`o`), persistent session resume (`resume_last_session` and chooser entry), queue reordering (`K`/`J` / `Shift+Up/Down`), queue next/append (`n`/`a`), non-destructive remove-from-queue (`r`) vs confirmed cache delete (`D`), clear queue (`C`), and retry failed downloads (`F5`)
 - Added YouTube Music interactive features: Like (`u`) / Dislike (`x`), Watch Radio (`w`) & Autoplay (`A`), Lyrics overlay (`y`), Add-to-Playlist picker (`P`), and offline playlist pinning (`p`) with LRU disk cache limits (`max_cache_size_mb`) and `--cache-status`
 - Added major UX & accessibility upgrades: built-in theme presets (`adaptive`, `high-contrast`, `light`, `colorblind`, `mono`), `NO_COLOR` support, optional `ascii_icons`, non-color status & focus indicators, inline `/` list filtering, `?` help overlay, single-row footer hints & toast bar, terminal window title sync, responsive narrow-terminal layout, configurable `[keybindings]`, cursor-based Search input, offline fallback with in-app re-login (`L`) on expired cookies, and fixed track play/pause indicators + MPRIS cover art & Play/Pause events
 - Added local CLI remote control (`ytermusic ctl status [--json]`, `play-pause`, `play`, `pause`, `next`, `prev`, `mute`, `shuffle`, `repeat`, `vol`)
 - Modernized GitHub Actions release workflow (replaced deprecated upload action with `softprops/action-gh-release@v2`, added `workflow_dispatch` test builds, and updated macOS x86_64 runner)

Beta b0.1.1f0.1
 - Added zero-DevTools browser authentication (`--login` interactive Chrome/Edge/Brave sign-in window via local CDP that works with Chrome v20 App-Bound Encryption on Windows, plus `--login [browser]`, `--import-cookies <file>`, improved `--with-auto-cookies`, `[global].auto_cookies` config option, interactive first-run setup, `rookie` + `yt-dlp --cookies-from-browser` fallback, and `0600` credential file permissions)
 - Play songs while they are still downloading by streaming from `.part` files via `stream-source` (upstream PR #151)
 - Show real `yt-dlp` download progress, kill orphaned `yt-dlp` processes on playlist switch, and prioritize downloading the playing song first (upstream PR #150)
 - Reduced memory footprint (~100MB -> ~15MB RSS on Linux), shared single API client, cached local DB in memory, and added `max_concurrent_fetches` config option (upstream PR #149)
 - Fixed `parallel_downloads` defaulting to `0` on fresh configs (upstream PR #147)
 - Fixed crash when pressing `r` on an empty playlist (upstream PR #141)
 - Improved brand account support (`X-Goog-AuthUser` header propagation, upstream PR #127) and `SAPISID` / `__Secure-3PAPISID` cookie parsing
 - Fixed `--files` crashing when `headers.txt` does not yet exist

Beta b0.1.1
 - Added `hide_channels_on_homepage` with a default value of `true` to the config file
 - Added `hide_albums_on_homepage` with a default value of `false` to the config file
 - Fixed default style to support transparency
 - Added more color configuration options

Beta b0.1.0
 - Fixed keyboard handling on windows
 - Improved error handling
 - Fixed youtube downloads
 - Made volume bar optional in config
 - Improved performance and updated dependencies

Alpha a0.0.11

- Added scrollable music view
- Added shuffle functionality
- Fixed some crashes while resizing the app
- Added error messages for invalid headers or cookies
- Added error messages for expired cookies

Alpha a0.0.10

- Speed up the download process
- Fix the download limit
- Fix music artists getting smashed together
- Fix the download manager not downloading all musics
- Improved stability
- Improved logs and added timings to better debug

Alpha a0.0.9:

- Progress info for downloads
- Mouse support on time bar
- Vertical volume bar
- Vertical volume bar supports mouse click
- Scroll to change volume and skip in timeline
- Improved the scrolling action
- Fixed the bug where the time bar would not update
- Debouncing the search input
- Changed the location of the cache folder to follow the XDG Base Directory Specification (By @FerrahWolfeh #20)
- More configuration options (By @ccgauche and @FerrahWolfeh)

Alpha a0.0.8

- Fixed scrolling
- Fixed audio-glitches
- Removed nightly flag use

Alpha a0.0.7

- Major changes in the API
- Fixed log file bloat issue

Alpha a0.0.6

- Fix: Fix a bug where the app would crash when trying to play a song that was not downloaded
- Fix: Improve the logger to not print the same error twice
- Improved startup time
- Fixed linux build
- Changed how task are distributed to the thread pool

Alpha a0.0.5

- Added local database cache to improve IO accesses
- Added searching for musics in the local library
- Greatly improved render performance and RAM usage
- Error management and error display in specific screen

Alpha a0.0.4

- Added menu navigation
- Added searching for musics
- Added new terminal backend

Alpha a0.0.3

- Mouse support to select playlist and music
- Download limiter
- Connection less music playing

Alpha a0.0.2

- Playlist selector
- Improved error management
- Improved TUI
- Performance upgrade
- Switch to Rustls instead of openSSL
```
