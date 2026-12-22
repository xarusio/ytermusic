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

fn init_logging() {
    let _ = std::fs::write(get_log_file_path(), "# YTerMusic log file\n\n");
    init().expect("Failed to initialize logger");
}

fn main() {
    if let Some(arg) = std::env::args().nth(1) {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{}", INTRODUCTION);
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
                println!("yt-dlp not found in PATH");
                println!("get it at https://github.com/yt-dlp/yt-dlp or set downloader = \"rusty_ytdl\" in config");
                std::io::stdin().read_line(&mut String::new()).unwrap();
                return;
            }
        }
    }

    STARTUP_TIME.log("Startup");

    // Spawn the clean task
    tasks::clean::spawn_clean_task();

    STARTUP_TIME.log("Spawned clean task");
    // Spawn the database getter task, first so the database is loaded for the other tasks
    tasks::local_musics::spawn_local_musics_task(updater_s.clone());
    STARTUP_TIME.log("Spawned local musics task");
    // Spawn the player task
    let (sa, player) = player_system(updater_s.clone());
    // Spawn the downloader system
    DOWNLOAD_MANAGER.spawn_system(ShutdownSignal, download_manager_handler(sa.clone()));
    STARTUP_TIME.log("Spawned system task");
    tasks::last_playlist::spawn_last_playlist_task(updater_s.clone());
    STARTUP_TIME.log("Spawned last playlist task");
    // Spawn the API task
    tasks::api::spawn_api_task(updater_s);
    STARTUP_TIME.log("Spawned api task");

    STARTUP_TIME.log("Running manager");
    let mut manager = Manager::new(sa, player).await;
    manager.run(&updater_r).unwrap();
}

fn app_start() {
    let (updater_s, updater_r) = flume::unbounded::<ManagerMessage>();
    let updater_s_c = updater_s.clone();
    ctrlc::set_handler(move || {
        info!("CTRL-C received");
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
