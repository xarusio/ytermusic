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

- Play your Youtube Music Playlist and Supermix.
- Memory efficient (Around 20MB of RAM while fully loaded)
- Cache all downloads and store them
- Work even without connection (If musics were already downloaded)
- Automatic background download manager
	### Check List 
	- [x] Playlist selector
	- [x] Error message display in the TUI
	- [x] Enable connection less music playing
	- [ ] Cache limit to not exceed some given disk space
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
- Install rust `https://rustup.rs` nightly
- Run `cargo build --release`
- The executable is in `target/release/ytermusic.exe` or `target/release/ytermusic`

## Usage

- Use your mouse to <kbd>click</kbd> in lists if your terminal has mouse support
- Press <kbd>Space</kbd> to play/pause
- Press <kbd>Enter</kbd> to select a playlist or a music
- Press <kbd>f</kbd> to search
- Press <kbd>s</kbd> to shuffle
- Press <kbd>r</kbd> to remove a music from the main playlist
- Press <kbd>Arrow Right</kbd> or <kbd>\></kbd> to skip 5 seconds
- Press <kbd>Arrow Left</kbd> or <kbd>\<</kbd> to go back 5 seconds
- Press <kbd>CTRL</kbd> + <kbd>Arrow Right</kbd> or <kbd>CTRL</kbd> + <kbd>\></kbd> to go to the next song
- Press <kbd>CTRL</kbd> + <kbd>Arrow Left</kbd> or <kbd>CTRL</kbd> + <kbd>\<</kbd> to go to the previous song
- Press <kbd>+</kbd> for volume up
- Press <kbd>-</kbd> for volume down
- Press <kbd>Arrow down</kbd> to scroll down
- Press <kbd>Arrow up</kbd> to scroll up
- Press <kbd>ESC</kbd> to exit the current menu
- Press <kbd>CTRL</kbd> + <kbd>C</kbd> or <kbd>CTRL</kbd> + <kbd>D</kbd> to exit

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
