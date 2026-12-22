use consts::{CACHE_DIR, CONFIG, INTRODUCTION};
use flume::{Receiver, Sender};
use log::{error, info};
use once_cell::sync::Lazy;
use structures::performance::STARTUP_TIME;
use term::{Manager, ManagerMessage};
use tokio::select;

use std::{future::Future, panic, path::Path, sync::RwLock};
use systems::{logger::init, player::player_system};

use crate::{
    structures::{media::run_window_handler, sound_action::download_manager_handler},
    systems::{logger::get_log_file_path, DOWNLOAD_MANAGER},
};

mod auth;
mod cdp_login;
mod config;
mod consts;
mod database;
mod errors;
mod remote;
mod shutdown;
mod structures;
mod systems;
mod term;
mod utils;
pub use shutdown::{is_shutdown_sent, shutdown, ShutdownSignal};
mod tasks;

pub use database::DATABASE;

// Changes the allocator to improve performance especially on Windows.
// On glibc Linux mimalloc keeps far more memory resident than the system allocator.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Returns freed heap memory to the OS. glibc otherwise keeps the memory freed after
/// the startup API responses cached for the whole session.
pub fn release_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::malloc_trim(0);
    }
}

fn run_service<T>(future: T) -> tokio::task::JoinHandle<()>
where
    T: Future + Send + 'static,
{
    tokio::task::spawn(async move {
        select! {
            _ = future => {},
            _ = ShutdownSignal => {},
        }
    })
}

static COOKIES: Lazy<RwLock<Option<String>>> = Lazy::new(|| RwLock::new(None));

pub fn try_get_cookies() -> Option<String> {
    let cookies = COOKIES.read().unwrap();
    cookies.clone()
}

pub fn clear_runtime_cookies() {
    if let Ok(mut cookies) = COOKIES.write() {
        *cookies = None;
    }
}

fn init_logging() {
    let _ = std::fs::write(get_log_file_path(), "# YTerMusic log file\n\n");
    init().expect("Failed to initialize logger");
}

fn print_cache_status() {
    DATABASE.load();
    let track_count = DATABASE.read().len();
    let bytes = ::database::cache_disk_usage_bytes(&CACHE_DIR);
    let mb = bytes as f64 / (1024.0 * 1024.0);
    let max_mb = CONFIG.global.max_cache_size_mb;
    let limit = if max_mb == 0 {
        "unlimited".to_string()
    } else {
        format!("{max_mb} MB")
    };
    let meta = ::database::load_cache_meta(&CACHE_DIR);

    println!("# YTerMusic cache status");
    println!(" - Cache directory: {}", CACHE_DIR.display());
    println!(" - Disk usage: {mb:.2} MB ({bytes} bytes)");
    println!(" - Cached tracks: {track_count}");
    println!(" - Configured max_cache_size_mb: {limit}");
    if meta.pinned_playlists.is_empty() {
        println!(" - Pinned playlists: none");
    } else {
        let mut names: Vec<_> = meta.pinned_playlists.iter().collect();
        names.sort_by_key(|(a, _)| *a);
        println!(" - Pinned playlists ({}):", names.len());
        for (name, ids) in names {
            println!("   * {name} ({} tracks)", ids.len());
        }
    }
}

fn main() {
    if let Some(arg) = std::env::args().nth(1) {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{}", INTRODUCTION);
                return;
            }
            "ctl" => {
                let rest: Vec<String> = std::env::args().skip(2).collect();
                if let Err(e) = remote::run_ctl_command(&rest) {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
                return;
            }
            "--cache-status" => {
                print_cache_status();
                return;
            }
            "--files" => {
                println!("# Location of ytermusic files");
                println!(" - Logs: {}", get_log_file_path().display());
                println!(" - Config: {}", auth::config_file_path().display());
                println!(" - Headers: {}", auth::headers_file_path().display());
                println!(" - Cache: {}", CACHE_DIR.display());
                return;
            }
            "--fix-db" => {
                DATABASE.fix_db();
                DATABASE.write();
                println!("[INFO] Database fixed");
                return;
            }
            "--clear-cache" => {
                match std::fs::remove_dir_all(&*CACHE_DIR) {
                    Ok(_) => {
                        println!("[INFO] Cache cleared");
                    }
                    Err(e) => {
                        println!("[ERROR] Can't clear cache: {e}");
                    }
                }
                return;
            }
            "--login" | "--auth" => {
                let browser = std::env::args().nth(2);
                if let Err(e) = auth::run_login_command(browser) {
                    eprintln!("Login failed: {e}");
                    std::process::exit(1);
                }
                return;
            }
            "--import-cookies" => {
                let Some(path) = std::env::args().nth(2) else {
                    eprintln!("Usage: ytermusic --import-cookies <path>");
                    std::process::exit(2);
                };
                if let Err(e) = auth::run_import_cookies_command(Path::new(&path)) {
                    eprintln!("Import failed: {e}");
                    std::process::exit(1);
                }
                return;
            }
            "--with-auto-cookies" => {
                init_logging();
                let param = std::env::args().nth(2);
                match auth::extract_browser_cookies(param.as_deref()) {
                    Ok(extracted) => {
                        *COOKIES.write().unwrap() = Some(extracted.cookie_header);
                        info!("Cookies loaded from {}", extracted.source);
                    }
                    Err(e) => {
                        eprintln!("Failed to load browser cookies: {e}");
                        log::error!("Failed to load browser cookies: {e}");
                        std::process::exit(1);
                    }
                }
            }
            e => {
                println!("Unknown argument `{e}`");
                println!("Here are the available arguments:");
                println!(" - ctl <command> [--json]: Control a running YTerMusic instance");
                println!(" - --cache-status: Show cache disk usage, limits, and pinned playlists");
                println!(" - --login [browser]: Extract & save YouTube Music cookies");
                println!(" - --import-cookies <file>: Import cookies from file");
                println!(" - --with-auto-cookies [browser]: Load browser cookies on launch");
                println!(" - --files: Show the location of the ytermusic files");
                println!(" - --clear-cache: Erase all the files in cache");
                println!(" - --fix-db: Fix the database");
                return;
            }
        }
    } else {
        init_logging();
        if let Some(browser) = CONFIG
            .global
            .auto_cookies
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            match auth::extract_browser_cookies(Some(browser)) {
                Ok(extracted) => {
                    *COOKIES.write().unwrap() = Some(extracted.cookie_header);
                    info!("Auto-loaded cookies from {}", extracted.source);
                }
                Err(e) => {
                    log::warn!("Auto-cookies ({browser}) failed: {e}; falling back to headers.txt");
                }
            }
        }
        if try_get_cookies().is_none()
            && auth::read_header_file().is_err()
            && !auth::run_first_run_setup()
        {
            return;
        }
    }
    panic::set_hook(Box::new(|e| {
        println!("{e}");
        error!("{e}");
        remote::cleanup_control_file();
        shutdown();
    }));
    app_start();
}

async fn app_start_main(updater_r: Receiver<ManagerMessage>, updater_s: Sender<ManagerMessage>) {
    STARTUP_TIME.log("Init");

    std::fs::create_dir_all(CACHE_DIR.join("downloads")).unwrap();

    if CONFIG.global.downloader == crate::config::DownloaderConfig::Ytdlp {
        match std::process::Command::new("yt-dlp")
            .arg("--version")
            .output()
        {
            Ok(out) if out.status.success() => {
                info!(
                    "yt-dlp found: {}",
                    String::from_utf8_lossy(&out.stdout).trim()
                );
            }
            _ => {
                println!("yt-dlp was not found in your PATH.");
                println!("Install yt-dlp using one of the commands below:");
                println!("  Windows: winget install yt-dlp.yt-dlp   (or: scoop install yt-dlp)");
                println!("  macOS:   brew install yt-dlp");
                println!("  Linux:   pipx install yt-dlp            (or your distro package manager, e.g. apt/pacman/dnf)");
                println!("More info: https://github.com/yt-dlp/yt-dlp");
                println!(
                    "Alternatively, set `downloader = \"rusty_ytdl\"` under [global] in `{}` (when built with `--features rusty-ytdl-backend`).",
                    auth::config_file_path().display()
                );
                println!("Press Enter to exit...");
                let _ = std::io::stdin().read_line(&mut String::new());
                return;
            }
        }
    }

    STARTUP_TIME.log("Startup");

    // Spawn the database getter task first so synchronous DATABASE.load() completes
    // before startup cache eviction or other tasks touch DATABASE.
    tasks::local_musics::spawn_local_musics_task(updater_s.clone());
    STARTUP_TIME.log("Spawned local musics task");

    // Spawn the clean task
    tasks::clean::spawn_clean_task();
    STARTUP_TIME.log("Spawned clean task");
    // Spawn the player task
    let (sa, player) = player_system(updater_s.clone());
    // Spawn the downloader system
    DOWNLOAD_MANAGER.spawn_system(ShutdownSignal, download_manager_handler(sa.clone()));
    STARTUP_TIME.log("Spawned system task");
    tasks::last_playlist::spawn_last_playlist_task(updater_s.clone());
    STARTUP_TIME.log("Spawned last playlist task");
    if CONFIG.global.remote_control {
        remote::spawn_remote_server(sa.clone(), updater_s.clone());
    }
    // Spawn the API task
    tasks::api::spawn_api_task(updater_s);
    STARTUP_TIME.log("Spawned api task");

    STARTUP_TIME.log("Running manager");
    let mut manager = Manager::new(sa, player).await;
    manager.run(&updater_r).unwrap();
    remote::cleanup_control_file();
}

fn app_start() {
    let (updater_s, updater_r) = flume::unbounded::<ManagerMessage>();
    let updater_s_c = updater_s.clone();
    ctrlc::set_handler(move || {
        info!("CTRL-C received");
        remote::cleanup_control_file();
        shutdown()
    })
    .expect("Error setting Ctrl-C handler");
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("Failed to build runtime")
            .block_on(async move {
                select! {
                    _ = app_start_main(updater_r, updater_s) => {},
                    _ = ShutdownSignal => {},
                };
            });
        info!("Runtime closed");
    });
    run_window_handler(&updater_s_c);
}
