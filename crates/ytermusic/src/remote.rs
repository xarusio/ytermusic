use std::{
    fmt::Write as FmtWrite,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    thread,
    time::Duration,
};

use flume::Sender;
use log::{info, warn};
use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::{
    consts::CACHE_DIR,
    is_shutdown_sent,
    structures::{
        sound_action::SoundAction,
        status_snapshot::{PlayerStatusSnapshot, PLAYER_STATUS},
    },
    term::ManagerMessage,
};

const CONTROL_FILENAME: &str = "control.json";
const MAX_REQUEST_BYTES: usize = 4096;
const MAX_RESPONSE_BYTES: usize = 65536;
const IO_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct ControlMeta {
    port: u16,
    token: String,
    pid: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ControlRequest {
    token: String,
    cmd: String,
    #[serde(default)]
    arg: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ControlResponse {
    ok: bool,
    message: String,
    #[serde(default)]
    status: Option<PlayerStatusSnapshot>,
}

impl ControlResponse {
    fn ok(message: impl Into<String>, status: Option<PlayerStatusSnapshot>) -> Self {
        Self {
            ok: true,
            message: message.into(),
            status,
        }
    }

    fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
            status: None,
        }
    }
}

fn generate_token() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    let mut token = String::with_capacity(32);
    for b in bytes {
        let _ = write!(token, "{b:02x}");
    }
    token
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn write_control_meta(cache_dir: &Path, meta: &ControlMeta) -> io::Result<()> {
    fs::create_dir_all(cache_dir)?;
    let bytes = serde_json::to_vec_pretty(meta)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let tmp_path = cache_dir.join(format!(".control.{}.tmp", std::process::id()));
    let target_path = cache_dir.join(CONTROL_FILENAME);

    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let write_res = (|| -> io::Result<()> {
        let mut file = opts.open(&tmp_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
        }
        file.write_all(&bytes)?;
        file.flush()?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp_path, &target_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

fn read_control_meta(cache_dir: &Path) -> Result<ControlMeta, String> {
    let path = cache_dir.join(CONTROL_FILENAME);
    let content = fs::read_to_string(&path).map_err(|_| {
        "YTerMusic is not running (or remote_control is disabled in config.toml).".to_string()
    })?;
    serde_json::from_str(&content)
        .map_err(|e| format!("Invalid remote control metadata at {}: {e}", path.display()))
}

fn cleanup_control_file_in(cache_dir: &Path) {
    let path = cache_dir.join(CONTROL_FILENAME);
    let Ok(content) = fs::read_to_string(&path) else {
        return;
    };
    let should_remove = match serde_json::from_str::<ControlMeta>(&content) {
        Ok(meta) => meta.pid == std::process::id(),
        Err(_) => true,
    };
    if should_remove {
        let _ = fs::remove_file(path);
    }
}

pub fn cleanup_control_file() {
    cleanup_control_file_in(&CACHE_DIR);
}

fn parse_volume_target(current: u8, arg: &str) -> Result<u8, String> {
    let trimmed = arg.trim();
    if trimmed.is_empty() {
        return Err("Missing volume argument (expected +N, -N, or 0..100)".to_string());
    }
    if let Some(rest) = trimmed.strip_prefix('+') {
        if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("Invalid volume delta '{trimmed}'"));
        }
        let delta: u16 = rest
            .parse()
            .map_err(|_| format!("Invalid volume delta '{trimmed}'"))?;
        Ok(u16::from(current).saturating_add(delta).min(100) as u8)
    } else if let Some(rest) = trimmed.strip_prefix('-') {
        if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("Invalid volume delta '{trimmed}'"));
        }
        let delta: u16 = rest
            .parse()
            .map_err(|_| format!("Invalid volume delta '{trimmed}'"))?;
        Ok(u16::from(current).saturating_sub(delta).min(100) as u8)
    } else {
        if !trimmed.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!(
                "Invalid volume '{trimmed}' (expected +N, -N, or 0..100)"
            ));
        }
        let value: u16 = trimmed
            .parse()
            .map_err(|_| format!("Invalid volume '{trimmed}'"))?;
        Ok(value.min(100) as u8)
    }
}

fn dispatch_request(
    req: ControlRequest,
    expected_token: &str,
    action_sender: &Sender<SoundAction>,
    get_status: &dyn Fn() -> PlayerStatusSnapshot,
) -> ControlResponse {
    if !constant_time_eq(&req.token, expected_token) {
        return ControlResponse::err("Unauthorized: invalid control token");
    }

    let send_action = |action: SoundAction, ok_msg: String| match action_sender.send(action) {
        Ok(()) => ControlResponse::ok(ok_msg, None),
        Err(_) => ControlResponse::err("Player channel closed"),
    };

    match req.cmd.as_str() {
        "play-pause" => send_action(SoundAction::PlayPause, "Toggled play/pause".to_string()),
        "play" => send_action(SoundAction::Play, "Resumed playback".to_string()),
        "pause" => send_action(SoundAction::Pause, "Paused playback".to_string()),
        "next" => send_action(SoundAction::Next(1), "Skipped to next track".to_string()),
        "prev" => send_action(
            SoundAction::Previous(1),
            "Skipped to previous track".to_string(),
        ),
        "mute" => send_action(SoundAction::ToggleMute, "Toggled mute".to_string()),
        "shuffle" => send_action(SoundAction::ToggleShuffle, "Toggled shuffle".to_string()),
        "repeat" => send_action(SoundAction::CycleRepeat, "Cycled repeat mode".to_string()),
        "vol" => {
            let Some(arg) = req.arg.as_deref() else {
                return ControlResponse::err("Usage: ytermusic ctl vol <+N|-N|0..100>");
            };
            let current = get_status().volume;
            match parse_volume_target(current, arg) {
                Ok(target) => send_action(
                    SoundAction::SetVolume(f32::from(target) / 100.0),
                    format!("Volume set to {target}%"),
                ),
                Err(msg) => ControlResponse::err(msg),
            }
        }
        "status" => ControlResponse::ok("OK", Some(get_status())),
        other => ControlResponse::err(format!("Unknown command '{other}'")),
    }
}

fn write_response(stream: &mut TcpStream, resp: &ControlResponse) {
    if let Ok(mut payload) = serde_json::to_string(resp) {
        payload.push('\n');
        let _ = stream.write_all(payload.as_bytes());
        let _ = stream.flush();
        let _ = stream.shutdown(std::net::Shutdown::Write);
    }
}

fn handle_client(
    mut stream: TcpStream,
    expected_token: &str,
    action_sender: &Sender<SoundAction>,
    get_status: &dyn Fn() -> PlayerStatusSnapshot,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let Ok(read_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_stream.take((MAX_REQUEST_BYTES + 1) as u64));
    let mut buf = Vec::new();
    let n = match reader.read_until(b'\n', &mut buf) {
        Ok(n) => n,
        Err(_) => return,
    };
    if n == 0 {
        return;
    }
    if buf.len() > MAX_REQUEST_BYTES {
        write_response(
            &mut stream,
            &ControlResponse::err("Request exceeds maximum size of 4096 bytes"),
        );
        return;
    }

    let line = match std::str::from_utf8(&buf) {
        Ok(s) => s.trim(),
        Err(_) => {
            write_response(&mut stream, &ControlResponse::err("Invalid UTF-8 request"));
            return;
        }
    };
    if line.is_empty() {
        return;
    }

    let response = match serde_json::from_str::<ControlRequest>(line) {
        Ok(req) => dispatch_request(req, expected_token, action_sender, get_status),
        Err(e) => ControlResponse::err(format!("Invalid request JSON: {e}")),
    };
    write_response(&mut stream, &response);
}

fn run_server_loop<F, S>(
    listener: TcpListener,
    token: String,
    action_sender: Sender<SoundAction>,
    should_stop: F,
    get_status: S,
) where
    F: Fn() -> bool,
    S: Fn() -> PlayerStatusSnapshot,
{
    while !should_stop() {
        match listener.accept() {
            Ok((stream, _)) => handle_client(stream, &token, &action_sender, &get_status),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                warn!("Remote control accept error: {e}");
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

pub fn spawn_remote_server(action_sender: Sender<SoundAction>, _updater_s: Sender<ManagerMessage>) {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(e) => {
            warn!("Failed to bind remote control server: {e}");
            return;
        }
    };
    let port = match listener.local_addr() {
        Ok(addr) => addr.port(),
        Err(e) => {
            warn!("Failed to read remote control local_addr: {e}");
            return;
        }
    };
    if let Err(e) = listener.set_nonblocking(true) {
        warn!("Failed to set remote control listener nonblocking: {e}");
        return;
    }

    let token = generate_token();
    let meta = ControlMeta {
        port,
        token: token.clone(),
        pid: std::process::id(),
    };
    if let Err(e) = write_control_meta(&CACHE_DIR, &meta) {
        warn!("Failed to write control.json: {e}");
        return;
    }
    info!("Remote control server listening on 127.0.0.1:{port}");

    let _ = thread::Builder::new()
        .name("ytermusic-remote-ctl".to_string())
        .spawn(move || {
            run_server_loop(listener, token, action_sender, is_shutdown_sent, || {
                PLAYER_STATUS.read().map(|s| s.clone()).unwrap_or_default()
            });
            cleanup_control_file();
        });
}

fn send_ctl_request(port: u16, req: &ControlRequest) -> Result<ControlResponse, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, IO_TIMEOUT).map_err(|_| {
        "Could not connect to running YTerMusic instance (it may have exited).".to_string()
    })?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let mut payload =
        serde_json::to_string(req).map_err(|e| format!("Failed to encode request: {e}"))?;
    payload.push('\n');
    stream
        .write_all(payload.as_bytes())
        .and_then(|()| stream.flush())
        .map_err(|e| format!("Failed to send control request: {e}"))?;

    let mut buf = Vec::new();
    let mut reader = BufReader::new(stream.take((MAX_RESPONSE_BYTES + 1) as u64));
    reader
        .read_until(b'\n', &mut buf)
        .map_err(|e| format!("Failed to read control response: {e}"))?;
    if buf.is_empty() {
        return Err("Empty response from YTerMusic control server".to_string());
    }
    if buf.len() > MAX_RESPONSE_BYTES {
        return Err("Response from YTerMusic control server was too large".to_string());
    }
    let line = std::str::from_utf8(&buf)
        .map_err(|e| format!("Invalid UTF-8 response: {e}"))?
        .trim();
    serde_json::from_str::<ControlResponse>(line).map_err(|e| format!("Invalid JSON response: {e}"))
}

fn format_mm_ss(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

fn format_status_line(s: &PlayerStatusSnapshot) -> String {
    let state = if s.state.is_empty() {
        "STOPPED".to_string()
    } else {
        s.state.to_ascii_uppercase()
    };
    let track = match (
        s.author.as_deref().filter(|a| !a.is_empty()),
        s.title.as_deref().filter(|t| !t.is_empty()),
    ) {
        (Some(author), Some(title)) => format!("{author} - {title}"),
        (None, Some(title)) => title.to_string(),
        _ => "No track".to_string(),
    };
    let mut parts = vec![format!("[{state}]"), track];
    if s.title.as_deref().is_some_and(|t| !t.is_empty()) || s.duration_secs > 0 {
        parts.push(format!(
            "({} / {})",
            format_mm_ss(s.elapsed_secs),
            format_mm_ss(s.duration_secs)
        ));
    }
    if s.muted {
        parts.push(format!("Vol: {}% [MUTE]", s.volume));
    } else {
        parts.push(format!("Vol: {}%", s.volume));
    }
    if s.shuffle {
        parts.push("[SHUF]".to_string());
    }
    match s.repeat.as_str() {
        "all" => parts.push("[RPT:ALL]".to_string()),
        "one" => parts.push("[RPT:1]".to_string()),
        _ => {}
    }
    if s.autoplay {
        parts.push("[AUTO]".to_string());
    }
    parts.join(" ")
}

const CTL_USAGE: &str = "Usage: ytermusic ctl <play-pause|play|pause|next|prev|mute|shuffle|repeat|status|vol <+N|-N|0..100>> [--json]";

pub fn run_ctl_command(args: &[String]) -> Result<(), String> {
    let mut json_output = false;
    let mut positional: Vec<&str> = Vec::new();
    for arg in args {
        if arg == "--json" {
            json_output = true;
        } else {
            positional.push(arg.as_str());
        }
    }

    let Some(&cmd) = positional.first() else {
        return Err(CTL_USAGE.to_string());
    };
    if cmd == "-h" || cmd == "--help" {
        println!("{CTL_USAGE}");
        return Ok(());
    }

    let valid_cmd = matches!(
        cmd,
        "play-pause"
            | "play"
            | "pause"
            | "next"
            | "prev"
            | "mute"
            | "shuffle"
            | "repeat"
            | "vol"
            | "status"
    );
    if !valid_cmd {
        return Err(format!("Unknown ctl command '{cmd}'.\n{CTL_USAGE}"));
    }

    let arg = positional.get(1).map(|s| (*s).to_string());
    if cmd == "vol" && arg.is_none() {
        return Err("Usage: ytermusic ctl vol <+N|-N|0..100>".to_string());
    }

    let meta = read_control_meta(&CACHE_DIR)?;
    let req = ControlRequest {
        token: meta.token,
        cmd: cmd.to_string(),
        arg,
    };
    let resp = send_ctl_request(meta.port, &req)?;
    if !resp.ok {
        return Err(resp.message);
    }

    if json_output {
        if let Some(status) = &resp.status {
            println!(
                "{}",
                serde_json::to_string_pretty(status).unwrap_or_else(|_| "{}".to_string())
            );
        } else {
            println!(
                "{}",
                serde_json::to_string_pretty(&resp).unwrap_or_else(|_| "{}".to_string())
            );
        }
    } else if let Some(status) = &resp.status {
        println!("{}", format_status_line(status));
    } else {
        println!("{}", resp.message);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    use super::*;

    fn start_test_server(
        token: &str,
        snapshot: PlayerStatusSnapshot,
    ) -> (
        u16,
        flume::Receiver<SoundAction>,
        Arc<AtomicBool>,
        thread::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let (action_s, action_r) = flume::unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = stop.clone();
        let token = token.to_string();
        let handle = thread::spawn(move || {
            run_server_loop(
                listener,
                token,
                action_s,
                move || stop_clone.load(Ordering::Relaxed),
                move || snapshot.clone(),
            );
        });
        (port, action_r, stop, handle)
    }

    #[test]
    fn parse_volume_target_handles_relative_absolute_clamping_and_errors() {
        assert_eq!(parse_volume_target(50, "+10").unwrap(), 60);
        assert_eq!(parse_volume_target(95, "+20").unwrap(), 100);
        assert_eq!(parse_volume_target(50, "-15").unwrap(), 35);
        assert_eq!(parse_volume_target(10, "-25").unwrap(), 0);
        assert_eq!(parse_volume_target(50, "75").unwrap(), 75);
        assert_eq!(parse_volume_target(50, "0").unwrap(), 0);
        assert_eq!(parse_volume_target(50, "100").unwrap(), 100);
        assert_eq!(parse_volume_target(50, "150").unwrap(), 100);

        assert!(parse_volume_target(50, "").is_err());
        assert!(parse_volume_target(50, "+").is_err());
        assert!(parse_volume_target(50, "-").is_err());
        assert!(parse_volume_target(50, "+-5").is_err());
        assert!(parse_volume_target(50, "abc").is_err());
    }

    #[test]
    fn format_status_line_renders_human_readable_summary() {
        let playing = PlayerStatusSnapshot {
            state: "playing".to_string(),
            title: Some("Bohemian Rhapsody".to_string()),
            author: Some("Queen".to_string()),
            elapsed_secs: 83,
            duration_secs: 355,
            volume: 60,
            muted: false,
            shuffle: true,
            repeat: "one".to_string(),
            autoplay: true,
            ..Default::default()
        };
        assert_eq!(
            format_status_line(&playing),
            "[PLAYING] Queen - Bohemian Rhapsody (1:23 / 5:55) Vol: 60% [SHUF] [RPT:1] [AUTO]"
        );

        let stopped = PlayerStatusSnapshot {
            state: "stopped".to_string(),
            volume: 40,
            muted: true,
            ..Default::default()
        };
        assert_eq!(
            format_status_line(&stopped),
            "[STOPPED] No track Vol: 40% [MUTE]"
        );
    }

    #[test]
    fn loopback_roundtrip_status_commands_vol_invalid_token_and_unknown_cmd() {
        let token = generate_token();
        assert_eq!(token.len(), 32);

        let initial_snapshot = PlayerStatusSnapshot {
            state: "playing".to_string(),
            title: Some("Test Track".to_string()),
            author: Some("Test Artist".to_string()),
            elapsed_secs: 42,
            duration_secs: 180,
            volume: 55,
            muted: false,
            shuffle: false,
            repeat: "off".to_string(),
            autoplay: false,
            ..Default::default()
        };

        let (port, action_r, stop, handle) = start_test_server(&token, initial_snapshot);

        // 1. Status succeeds and reflects snapshot
        let status_resp = send_ctl_request(
            port,
            &ControlRequest {
                token: token.clone(),
                cmd: "status".to_string(),
                arg: None,
            },
        )
        .unwrap();
        assert!(status_resp.ok);
        let snap = status_resp.status.unwrap();
        assert_eq!(snap.state, "playing");
        assert_eq!(snap.title.as_deref(), Some("Test Track"));
        assert_eq!(snap.volume, 55);

        // 2. Invalid token is rejected without emitting any SoundAction
        let unauth = send_ctl_request(
            port,
            &ControlRequest {
                token: "00000000000000000000000000000000".to_string(),
                cmd: "play-pause".to_string(),
                arg: None,
            },
        )
        .unwrap();
        assert!(!unauth.ok);
        assert!(action_r.try_recv().is_err());

        // 3. Valid playback commands dispatch expected SoundActions
        let cmds = [
            "play-pause",
            "play",
            "pause",
            "next",
            "prev",
            "mute",
            "shuffle",
            "repeat",
        ];
        for cmd in cmds {
            let resp = send_ctl_request(
                port,
                &ControlRequest {
                    token: token.clone(),
                    cmd: cmd.to_string(),
                    arg: None,
                },
            )
            .unwrap();
            assert!(resp.ok, "cmd {cmd} failed: {}", resp.message);
        }
        assert!(matches!(
            action_r.try_recv().unwrap(),
            SoundAction::PlayPause
        ));
        assert!(matches!(action_r.try_recv().unwrap(), SoundAction::Play));
        assert!(matches!(action_r.try_recv().unwrap(), SoundAction::Pause));
        assert!(matches!(action_r.try_recv().unwrap(), SoundAction::Next(1)));
        assert!(matches!(
            action_r.try_recv().unwrap(),
            SoundAction::Previous(1)
        ));
        assert!(matches!(
            action_r.try_recv().unwrap(),
            SoundAction::ToggleMute
        ));
        assert!(matches!(
            action_r.try_recv().unwrap(),
            SoundAction::ToggleShuffle
        ));
        assert!(matches!(
            action_r.try_recv().unwrap(),
            SoundAction::CycleRepeat
        ));

        // 4. Relative volume uses snapshot.volume (55 + 10 = 65 -> 0.65)
        let vol_resp = send_ctl_request(
            port,
            &ControlRequest {
                token: token.clone(),
                cmd: "vol".to_string(),
                arg: Some("+10".to_string()),
            },
        )
        .unwrap();
        assert!(vol_resp.ok);
        match action_r.try_recv().unwrap() {
            SoundAction::SetVolume(v) => assert!((v - 0.65).abs() < 1e-5),
            other => panic!("expected SetVolume, got {other:?}"),
        }

        // 5. Invalid volume & unknown command return ok=false
        let bad_vol = send_ctl_request(
            port,
            &ControlRequest {
                token: token.clone(),
                cmd: "vol".to_string(),
                arg: Some("loud".to_string()),
            },
        )
        .unwrap();
        assert!(!bad_vol.ok);

        let unknown = send_ctl_request(
            port,
            &ControlRequest {
                token: token.clone(),
                cmd: "explode".to_string(),
                arg: None,
            },
        )
        .unwrap();
        assert!(!unknown.ok);

        // 6. Oversized request (> 4096 bytes) is rejected safely
        let oversized = send_ctl_request(
            port,
            &ControlRequest {
                token: token.clone(),
                cmd: "status".to_string(),
                arg: Some("x".repeat(5000)),
            },
        )
        .unwrap();
        assert!(!oversized.ok);

        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    #[test]
    fn control_meta_write_read_and_pid_safe_cleanup() {
        let dir =
            std::env::temp_dir().join(format!("ytermusic-remote-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        let other_pid_meta = ControlMeta {
            port: 12345,
            token: generate_token(),
            pid: std::process::id().wrapping_add(999_999),
        };
        write_control_meta(&dir, &other_pid_meta).unwrap();
        assert_eq!(read_control_meta(&dir).unwrap(), other_pid_meta);
        // Should NOT delete another process's control file
        cleanup_control_file_in(&dir);
        assert!(dir.join(CONTROL_FILENAME).exists());

        let own_meta = ControlMeta {
            port: 54321,
            token: generate_token(),
            pid: std::process::id(),
        };
        write_control_meta(&dir, &own_meta).unwrap();
        assert_eq!(read_control_meta(&dir).unwrap(), own_meta);
        // Should delete own control file
        cleanup_control_file_in(&dir);
        assert!(!dir.join(CONTROL_FILENAME).exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
