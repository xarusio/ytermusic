use std::{
    ffi::OsStr,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

use log::info;
use serde_json::{json, Value};
use ytpapi2::HeaderValue;

use crate::auth::{
    confirm_save_despite_warning, format_cookie_header, is_youtube_domain, now_unix, push_cookie,
    validate_live_sync, ParsedAuthInput,
};

const SIGNIN_URL: &str =
    "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fmusic.youtube.com%2F";
const CDP_STARTUP_TIMEOUT: Duration = Duration::from_secs(15);
const SIGNIN_POLL_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_WS_PAYLOAD: usize = 16 * 1024 * 1024;
const MAX_HTTP_HEADER_BYTES: usize = 16 * 1024;

static LOGIN_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserBinary {
    pub name: &'static str,
    pub path: PathBuf,
}

fn find_in_path(names: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn first_existing_file(paths: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    paths.into_iter().find(|p| p.is_file())
}

fn normalize_browser_hint(preferred: Option<&str>) -> Option<&str> {
    let raw = preferred?.trim();
    if raw.is_empty() {
        return None;
    }
    let base = raw.split([':', '+']).next().unwrap_or(raw).trim();
    if base.is_empty()
        || base.eq_ignore_ascii_case("auto")
        || base.eq_ignore_ascii_case("all")
        || base.eq_ignore_ascii_case("window")
        || base.eq_ignore_ascii_case("browser")
        || base.eq_ignore_ascii_case("interactive")
    {
        return None;
    }
    Some(base)
}

fn canonical_chromium_id(hint: &str) -> Option<&'static str> {
    match hint.to_ascii_lowercase().as_str() {
        "chrome" | "google-chrome" => Some("chrome"),
        "edge" | "msedge" | "microsoft-edge" => Some("edge"),
        "brave" | "brave-browser" => Some("brave"),
        "chromium" | "chromium-browser" => Some("chromium"),
        "vivaldi" => Some("vivaldi"),
        "opera" | "opera-gx" | "opera_gx" => Some("opera"),
        _ => None,
    }
}

fn find_specific_chromium(id: &str) -> Option<BrowserBinary> {
    #[cfg(target_os = "windows")]
    {
        let roots: Vec<PathBuf> = ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .collect();

        let (display, rels, exes): (&'static str, &[&str], &[&str]) = match id {
            "chrome" => (
                "Google Chrome",
                &[r"Google\Chrome\Application\chrome.exe"],
                &["chrome.exe"],
            ),
            "edge" => (
                "Microsoft Edge",
                &[r"Microsoft\Edge\Application\msedge.exe"],
                &["msedge.exe"],
            ),
            "brave" => (
                "Brave",
                &[r"BraveSoftware\Brave-Browser\Application\brave.exe"],
                &["brave.exe"],
            ),
            "chromium" => (
                "Chromium",
                &[r"Chromium\Application\chrome.exe"],
                &["chromium.exe"],
            ),
            "vivaldi" => (
                "Vivaldi",
                &[r"Vivaldi\Application\vivaldi.exe"],
                &["vivaldi.exe"],
            ),
            "opera" => (
                "Opera",
                &[
                    r"Programs\Opera\opera.exe",
                    r"Opera\opera.exe",
                    r"Programs\Opera GX\opera.exe",
                ],
                &["opera.exe"],
            ),
            _ => return None,
        };

        let candidates = roots
            .iter()
            .flat_map(|root| rels.iter().map(move |rel| root.join(rel)));
        if let Some(path) = first_existing_file(candidates).or_else(|| find_in_path(exes)) {
            return Some(BrowserBinary {
                name: display,
                path,
            });
        }
        None
    }

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let (display, app_rel, bins): (&'static str, &str, &[&str]) = match id {
            "chrome" => (
                "Google Chrome",
                "Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                &["google-chrome"],
            ),
            "edge" => (
                "Microsoft Edge",
                "Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
                &["microsoft-edge"],
            ),
            "brave" => (
                "Brave",
                "Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
                &["brave-browser"],
            ),
            "chromium" => (
                "Chromium",
                "Applications/Chromium.app/Contents/MacOS/Chromium",
                &["chromium"],
            ),
            "vivaldi" => (
                "Vivaldi",
                "Applications/Vivaldi.app/Contents/MacOS/Vivaldi",
                &["vivaldi"],
            ),
            "opera" => (
                "Opera",
                "Applications/Opera.app/Contents/MacOS/Opera",
                &["opera"],
            ),
            _ => return None,
        };
        let mut paths = vec![PathBuf::from("/").join(app_rel)];
        if let Some(home_dir) = home {
            paths.push(home_dir.join(app_rel));
        }
        if let Some(path) = first_existing_file(paths).or_else(|| find_in_path(bins)) {
            return Some(BrowserBinary {
                name: display,
                path,
            });
        }
        None
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let (display, bins): (&'static str, &[&str]) = match id {
            "chrome" => (
                "Google Chrome",
                &[
                    "google-chrome",
                    "google-chrome-stable",
                    "google-chrome-beta",
                    "chrome",
                ],
            ),
            "edge" => (
                "Microsoft Edge",
                &[
                    "microsoft-edge",
                    "microsoft-edge-stable",
                    "microsoft-edge-beta",
                ],
            ),
            "brave" => ("Brave", &["brave-browser", "brave"]),
            "chromium" => ("Chromium", &["chromium", "chromium-browser"]),
            "vivaldi" => ("Vivaldi", &["vivaldi", "vivaldi-stable"]),
            "opera" => ("Opera", &["opera"]),
            _ => return None,
        };
        let mut extra_paths = Vec::new();
        for bin in bins {
            for prefix in ["/usr/bin", "/usr/local/bin", "/snap/bin"] {
                extra_paths.push(Path::new(prefix).join(bin));
            }
        }
        if let Some(path) = find_in_path(bins).or_else(|| first_existing_file(extra_paths)) {
            return Some(BrowserBinary {
                name: display,
                path,
            });
        }
        None
    }
}

pub fn find_chromium_binary(preferred: Option<&str>) -> Option<BrowserBinary> {
    let default_order = ["chrome", "edge", "brave", "chromium", "vivaldi", "opera"];
    if let Some(hint) = normalize_browser_hint(preferred) {
        if let Some(id) = canonical_chromium_id(hint) {
            if let Some(bin) = find_specific_chromium(id) {
                return Some(bin);
            }
        }
    }
    for id in default_order {
        if let Some(bin) = find_specific_chromium(id) {
            return Some(bin);
        }
    }
    None
}

struct BrowserSessionGuard {
    child: Child,
    profile_dir: PathBuf,
}

impl BrowserSessionGuard {
    fn spawn(browser: &BrowserBinary, port: u16) -> Result<Self, String> {
        let seq = LOGIN_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let profile_dir =
            std::env::temp_dir().join(format!("ytermusic-login-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&profile_dir)
            .map_err(|e| format!("Failed to create temporary browser profile: {e}"))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&profile_dir, std::fs::Permissions::from_mode(0o700));
        }

        let user_data_arg = format!("--user-data-dir={}", profile_dir.display());
        let port_arg = format!("--remote-debugging-port={port}");
        let origin_arg = format!("--remote-allow-origins=http://127.0.0.1:{port}");
        let app_arg = format!("--app={SIGNIN_URL}");

        let child = match Command::new(&browser.path)
            .args([
                OsStr::new(&user_data_arg),
                OsStr::new(&port_arg),
                OsStr::new(&origin_arg),
                OsStr::new("--no-first-run"),
                OsStr::new("--no-default-browser-check"),
                OsStr::new("--disable-default-apps"),
                OsStr::new("--window-size=960,760"),
                OsStr::new(&app_arg),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&profile_dir);
                return Err(format!(
                    "Failed to launch {} (`{}`): {e}",
                    browser.name,
                    browser.path.display()
                ));
            }
        };

        Ok(Self { child, profile_dir })
    }

    fn close_gracefully(&mut self, cdp: &mut CdpClient) {
        let _ = cdp.call("Browser.close", json!({}));
        for _ in 0..20 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for BrowserSessionGuard {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        for _ in 0..10 {
            if !self.profile_dir.exists() || std::fs::remove_dir_all(&self.profile_dir).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

fn decode_chunked_body(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut pos = 0;
    loop {
        let Some(rel_end) = raw[pos..].windows(2).position(|w| w == b"\r\n") else {
            return Err("Incomplete HTTP chunked header".to_string());
        };
        let size_line = std::str::from_utf8(&raw[pos..pos + rel_end])
            .map_err(|_| "Invalid UTF-8 in chunk size".to_string())?;
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex_part, 16)
            .map_err(|_| format!("Invalid chunk length `{hex_part}`"))?;
        pos += rel_end + 2;
        if chunk_len == 0 {
            break;
        }
        if pos + chunk_len + 2 > raw.len() {
            return Err("Truncated HTTP chunked body".to_string());
        }
        out.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len + 2;
    }
    Ok(out)
}

fn http_get_json(port: u16, path: &str) -> Result<Value, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .map_err(|e| format!("CDP HTTP connect error: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("CDP HTTP write error: {e}"))?;

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|e| format!("CDP HTTP read error: {e}"))?;

    let header_end =
        find_header_end(&raw).ok_or_else(|| "Invalid HTTP response from browser".to_string())?;
    let head = std::str::from_utf8(&raw[..header_end])
        .map_err(|_| "Non-UTF-8 HTTP response header".to_string())?;
    let status_line = head.lines().next().unwrap_or("");
    if !status_line.contains(" 200 ") {
        return Err(format!("Browser CDP HTTP returned `{status_line}`"));
    }

    let is_chunked = head.lines().any(|line| {
        line.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
        })
    });

    let body_slice = &raw[header_end..];
    let decoded;
    let body = if is_chunked {
        decoded = decode_chunked_body(body_slice)?;
        decoded.as_slice()
    } else {
        body_slice
    };

    serde_json::from_slice(body).map_err(|e| format!("Invalid CDP JSON response: {e}"))
}

fn extract_ws_path(ws_url: &str) -> Result<String, String> {
    let rest = ws_url
        .strip_prefix("ws://")
        .or_else(|| ws_url.strip_prefix("wss://"))
        .ok_or_else(|| format!("Unexpected WebSocket URL: `{ws_url}`"))?;
    let idx = rest
        .find('/')
        .ok_or_else(|| format!("WebSocket URL missing path: `{ws_url}`"))?;
    Ok(rest[idx..].to_string())
}

struct CdpClient {
    stream: TcpStream,
    next_id: u64,
}

impl CdpClient {
    fn connect(port: u16, ws_path: &str) -> Result<Self, String> {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
            .map_err(|e| format!("CDP WebSocket connect error: {e}"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

        let upgrade = format!(
            "GET {ws_path} HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Origin: http://127.0.0.1:{port}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        stream
            .write_all(upgrade.as_bytes())
            .map_err(|e| format!("CDP WebSocket upgrade write failed: {e}"))?;
        stream
            .flush()
            .map_err(|e| format!("CDP WebSocket flush failed: {e}"))?;

        let mut header_buf = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            if header_buf.len() >= MAX_HTTP_HEADER_BYTES {
                return Err("CDP WebSocket upgrade header too large".to_string());
            }
            let n = stream
                .read(&mut byte)
                .map_err(|e| format!("CDP WebSocket upgrade read failed: {e}"))?;
            if n == 0 {
                return Err("Browser closed connection during CDP handshake".to_string());
            }
            header_buf.push(byte[0]);
            if header_buf.ends_with(b"\r\n\r\n") {
                break;
            }
        }

        let head = std::str::from_utf8(&header_buf)
            .map_err(|_| "Invalid UTF-8 in CDP WebSocket handshake".to_string())?;
        let status_line = head.lines().next().unwrap_or("");
        if !status_line.contains(" 101 ") {
            return Err(format!("CDP WebSocket upgrade rejected: `{status_line}`"));
        }

        Ok(Self { stream, next_id: 1 })
    }

    fn write_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let len = payload.len();
        let mut header = Vec::with_capacity(14);
        header.push(0x80 | (opcode & 0x0F));
        if len <= 125 {
            header.push(0x80 | (len as u8));
        } else if len <= u16::MAX as usize {
            header.push(0x80 | 126);
            header.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            header.push(0x80 | 127);
            header.extend_from_slice(&(len as u64).to_be_bytes());
        }

        let mask: [u8; 4] = rand::random();
        header.extend_from_slice(&mask);

        let mut masked = payload.to_vec();
        for (i, b) in masked.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }

        self.stream
            .write_all(&header)
            .and_then(|_| self.stream.write_all(&masked))
            .and_then(|_| self.stream.flush())
            .map_err(|e| format!("CDP WebSocket write error: {e}"))
    }

    fn read_raw_frame(&mut self) -> Result<(bool, u8, Vec<u8>), String> {
        let mut hdr = [0u8; 2];
        self.stream
            .read_exact(&mut hdr)
            .map_err(|e| format!("CDP WebSocket read error: {e}"))?;

        let fin = (hdr[0] & 0x80) != 0;
        let opcode = hdr[0] & 0x0F;
        let masked = (hdr[1] & 0x80) != 0;
        let len_code = hdr[1] & 0x7F;

        let len: usize = match len_code {
            0..=125 => usize::from(len_code),
            126 => {
                let mut ext = [0u8; 2];
                self.stream
                    .read_exact(&mut ext)
                    .map_err(|e| format!("CDP WebSocket length read error: {e}"))?;
                usize::from(u16::from_be_bytes(ext))
            }
            _ => {
                let mut ext = [0u8; 8];
                self.stream
                    .read_exact(&mut ext)
                    .map_err(|e| format!("CDP WebSocket length read error: {e}"))?;
                let raw_len = u64::from_be_bytes(ext);
                usize::try_from(raw_len)
                    .map_err(|_| "CDP WebSocket frame exceeds usize".to_string())?
            }
        };

        if len > MAX_WS_PAYLOAD {
            return Err(format!("CDP WebSocket frame too large ({len} bytes)"));
        }

        let mask_key = if masked {
            let mut key = [0u8; 4];
            self.stream
                .read_exact(&mut key)
                .map_err(|e| format!("CDP WebSocket mask read error: {e}"))?;
            Some(key)
        } else {
            None
        };

        let mut payload = vec![0u8; len];
        self.stream
            .read_exact(&mut payload)
            .map_err(|e| format!("CDP WebSocket payload read error: {e}"))?;

        if let Some(mask) = mask_key {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
        }

        Ok((fin, opcode, payload))
    }

    fn read_text_message(&mut self) -> Result<String, String> {
        let mut message = Vec::new();
        let mut collecting = false;

        loop {
            let (fin, opcode, payload) = self.read_raw_frame()?;
            match opcode {
                0x8 => return Err("CDP WebSocket closed by browser".to_string()),
                0x9 => {
                    self.write_frame(0xA, &payload)?;
                }
                0xA => {}
                0x1 => {
                    if fin && !collecting {
                        return String::from_utf8(payload)
                            .map_err(|_| "Invalid UTF-8 in CDP text frame".to_string());
                    }
                    message = payload;
                    collecting = !fin;
                    if fin {
                        return String::from_utf8(message)
                            .map_err(|_| "Invalid UTF-8 in CDP text frame".to_string());
                    }
                }
                0x0 => {
                    if !collecting {
                        continue;
                    }
                    if message.len().saturating_add(payload.len()) > MAX_WS_PAYLOAD {
                        return Err("CDP fragmented message too large".to_string());
                    }
                    message.extend_from_slice(&payload);
                    if fin {
                        return String::from_utf8(message)
                            .map_err(|_| "Invalid UTF-8 in CDP text message".to_string());
                    }
                }
                _ => {}
            }
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;

        let req = json!({
            "id": id,
            "method": method,
            "params": params,
        });
        let text = req.to_string();
        self.write_frame(0x1, text.as_bytes())?;

        loop {
            let msg = self.read_text_message()?;
            let val: Value =
                serde_json::from_str(&msg).map_err(|e| format!("Invalid CDP JSON: {e}"))?;
            if val.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = val.get("error") {
                    return Err(format!("CDP {method} failed: {err}"));
                }
                return Ok(val.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }
}

pub fn cdp_cookies_to_header(cookies_result: &Value, now: u64) -> Option<String> {
    let items = cookies_result.get("cookies")?.as_array()?;
    let mut collected: Vec<(String, String, bool)> = Vec::new();
    for item in items {
        let Some(domain) = item.get("domain").and_then(Value::as_str) else {
            continue;
        };
        if !is_youtube_domain(domain) {
            continue;
        }
        // Chrome CDP sets `expires: -1` for session cookies.
        let expires = item.get("expires").and_then(Value::as_f64).unwrap_or(-1.0);
        if expires > 0.0 && (expires as u64) < now {
            continue;
        }
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let Some(value) = item.get("value").and_then(Value::as_str) else {
            continue;
        };
        push_cookie(
            &mut collected,
            domain,
            name.trim().to_string(),
            value.trim().to_string(),
        );
    }
    format_cookie_header(&collected)
}

fn has_music_page_target(targets_result: &Value) -> bool {
    targets_result
        .get("targetInfos")
        .and_then(Value::as_array)
        .is_some_and(|targets| {
            targets.iter().any(|target| {
                let is_page = target.get("type").and_then(Value::as_str) == Some("page");
                let is_music = target
                    .get("url")
                    .and_then(Value::as_str)
                    .is_some_and(|u| u.starts_with("https://music.youtube.com"));
                is_page && is_music
            })
        })
}

pub fn login_via_browser_window(
    preferred_browser: Option<&str>,
) -> Result<(ParsedAuthInput, String), String> {
    let browser = find_chromium_binary(preferred_browser).ok_or_else(|| {
        "No Chromium-based browser (Chrome, Edge, Brave, Chromium, Vivaldi, or Opera) was found.\nInstall Chrome/Edge/Brave or use `--import-cookies <file>`."
            .to_string()
    })?;

    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("Failed to allocate local debugging port: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Failed to inspect local debugging port: {e}"))?
        .port();
    drop(listener);

    let mut session = BrowserSessionGuard::spawn(&browser, port)?;

    let startup_deadline = Instant::now() + CDP_STARTUP_TIMEOUT;
    let version = loop {
        if matches!(session.child.try_wait(), Ok(Some(_))) {
            return Err(format!(
                "{} exited before remote debugging started.",
                browser.name
            ));
        }
        if let Ok(json) = http_get_json(port, "/json/version") {
            break json;
        }
        if Instant::now() >= startup_deadline {
            return Err(format!(
                "Timed out waiting for {} remote debugging endpoint on 127.0.0.1:{port}.",
                browser.name
            ));
        }
        thread::sleep(Duration::from_millis(200));
    };

    let ws_url = version
        .get("webSocketDebuggerUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| "Browser /json/version response missing webSocketDebuggerUrl".to_string())?;
    let ws_path = extract_ws_path(ws_url)?;

    let user_agent = version
        .get("User-Agent")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|ua| {
            !ua.is_empty() && !ua.contains("HeadlessChrome") && HeaderValue::from_str(ua).is_ok()
        })
        .map(ToOwned::to_owned);

    let mut cdp = CdpClient::connect(port, &ws_path)?;

    println!(
        "Opened {} sign-in window. Sign in to YouTube Music; this will complete automatically once Music loads (Ctrl+C to cancel).",
        browser.name
    );

    let poll_deadline = Instant::now() + SIGNIN_POLL_TIMEOUT;
    loop {
        if Instant::now() >= poll_deadline {
            return Err("Timed out waiting for sign-in after 5 minutes.".to_string());
        }
        if matches!(session.child.try_wait(), Ok(Some(_))) {
            return Err("Browser window closed before sign-in completed.".to_string());
        }

        let targets = match cdp.call("Target.getTargets", json!({})) {
            Ok(val) => val,
            Err(err) => {
                if matches!(session.child.try_wait(), Ok(Some(_))) {
                    return Err("Browser window closed before sign-in completed.".to_string());
                }
                return Err(err);
            }
        };

        if has_music_page_target(&targets) {
            let cookies_res = cdp.call("Storage.getCookies", json!({}))?;
            if cdp_cookies_to_header(&cookies_res, now_unix()).is_some() {
                thread::sleep(Duration::from_millis(1500));
                let settled = cdp.call("Storage.getCookies", json!({}))?;
                if let Some(cookie) = cdp_cookies_to_header(&settled, now_unix()) {
                    let parsed = ParsedAuthInput {
                        cookie,
                        user_agent: user_agent.clone(),
                        auth_user: None,
                    };
                    match validate_live_sync(&parsed) {
                        Ok(()) => {
                            println!("Verified! Account session is valid.");
                            session.close_gracefully(&mut cdp);
                            return Ok((parsed, format!("{} sign-in window", browser.name)));
                        }
                        Err((_, false)) => {
                            info!("Waiting for YouTube Music session cookies to finish settling");
                        }
                        Err((msg, true)) => {
                            session.close_gracefully(&mut cdp);
                            if confirm_save_despite_warning(&msg) {
                                return Ok((parsed, format!("{} sign-in window", browser.name)));
                            }
                            return Err(msg);
                        }
                    }
                }
            }
        }

        thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cdp_cookies_handles_session_expiry_and_music_precedence() {
        let now = 1_700_000_000;
        let payload = json!({
            "cookies": [
                { "domain": ".example.com", "name": "OTHER", "value": "x", "expires": -1 },
                { "domain": ".youtube.com", "name": "SAPISID", "value": "base_sap", "expires": -1 },
                { "domain": "music.youtube.com", "name": "SAPISID", "value": "music_sap", "expires": -1 },
                { "domain": ".youtube.com", "name": "OLD", "value": "expired", "expires": 1_600_000_000.0 },
                { "domain": ".youtube.com", "name": "SID", "value": "sid_ok", "expires": 1_800_000_000.0 }
            ]
        });

        let header = cdp_cookies_to_header(&payload, now).unwrap();
        assert!(header.contains("SAPISID=music_sap"));
        assert!(!header.contains("base_sap"));
        assert!(!header.contains("OLD=expired"));
        assert!(!header.contains("OTHER=x"));
        assert!(header.contains("SID=sid_ok"));
    }

    #[test]
    fn cdp_cookies_accepts_3papisid_and_rejects_missing_sapisid() {
        let now = 1_700_000_000;
        let missing = json!({
            "cookies": [
                { "domain": ".youtube.com", "name": "SID", "value": "only_sid", "expires": -1 }
            ]
        });
        assert_eq!(cdp_cookies_to_header(&missing, now), None);

        let secure = json!({
            "cookies": [
                { "domain": ".youtube.com", "name": "__Secure-3PAPISID", "value": "sec_sap", "expires": -1 }
            ]
        });
        assert_eq!(
            cdp_cookies_to_header(&secure, now).as_deref(),
            Some("__Secure-3PAPISID=sec_sap")
        );
    }

    #[test]
    fn decodes_chunked_http_body_and_ws_path() {
        let chunked = b"7\r\n{\"ok\": \r\n5\r\ntrue}\r\n0\r\n\r\n";
        assert_eq!(decode_chunked_body(chunked).unwrap(), br#"{"ok": true}"#);
        assert_eq!(
            extract_ws_path("ws://127.0.0.1:9222/devtools/browser/abc").unwrap(),
            "/devtools/browser/abc"
        );
        assert!(extract_ws_path("http://127.0.0.1:9222/").is_err());
    }

    fn server_read_frame(stream: &mut TcpStream) -> (u8, Vec<u8>) {
        let mut hdr = [0u8; 2];
        stream.read_exact(&mut hdr).unwrap();
        let opcode = hdr[0] & 0x0F;
        let masked = (hdr[1] & 0x80) != 0;
        assert!(masked, "client WebSocket frames must be masked");
        let len_code = hdr[1] & 0x7F;
        let len = match len_code {
            0..=125 => usize::from(len_code),
            126 => {
                let mut ext = [0u8; 2];
                stream.read_exact(&mut ext).unwrap();
                usize::from(u16::from_be_bytes(ext))
            }
            _ => {
                let mut ext = [0u8; 8];
                stream.read_exact(&mut ext).unwrap();
                usize::try_from(u64::from_be_bytes(ext)).unwrap()
            }
        };
        let mut mask = [0u8; 4];
        stream.read_exact(&mut mask).unwrap();
        let mut payload = vec![0u8; len];
        stream.read_exact(&mut payload).unwrap();
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
        (opcode, payload)
    }

    fn server_write_frame(stream: &mut TcpStream, fin: bool, opcode: u8, payload: &[u8]) {
        let mut frame = Vec::new();
        frame.push((if fin { 0x80 } else { 0x00 }) | (opcode & 0x0F));
        let len = payload.len();
        if len <= 125 {
            frame.push(len as u8);
        } else {
            frame.push(126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        }
        frame.extend_from_slice(payload);
        stream.write_all(&frame).unwrap();
        stream.flush().unwrap();
    }

    #[test]
    fn loopback_cdp_client_handles_http_ws_ping_and_fragmentation() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let expected_origin = format!("Origin: http://127.0.0.1:{port}");

        let server = thread::spawn(move || {
            // 1. Handle HTTP /json/version request
            let (mut http_stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let n = http_stream.read(&mut buf).unwrap();
            let req = std::str::from_utf8(&buf[..n]).unwrap();
            assert!(req.starts_with("GET /json/version HTTP/1.1"));
            let body = format!(
                r#"{{"Browser":"Chrome/158.0","User-Agent":"Mozilla/5.0 Test","webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/browser/test-id"}}"#
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            http_stream.write_all(resp.as_bytes()).unwrap();
            drop(http_stream);

            // 2. Handle WebSocket handshake and CDP calls
            let (mut ws_stream, _) = listener.accept().unwrap();
            let mut hs_buf = Vec::new();
            let mut byte = [0u8; 1];
            while !hs_buf.ends_with(b"\r\n\r\n") {
                ws_stream.read_exact(&mut byte).unwrap();
                hs_buf.push(byte[0]);
            }
            let hs = std::str::from_utf8(&hs_buf).unwrap();
            assert!(hs.contains("GET /devtools/browser/test-id HTTP/1.1"));
            assert!(hs.contains(&expected_origin));
            ws_stream
                .write_all(
                    b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: dummy\r\n\r\n",
                )
                .unwrap();

            // Read Target.getTargets, send an event + ping first, then respond.
            let (op, req1) = server_read_frame(&mut ws_stream);
            assert_eq!(op, 0x1);
            let req1_json: Value = serde_json::from_slice(&req1).unwrap();
            assert_eq!(req1_json["method"], "Target.getTargets");

            server_write_frame(&mut ws_stream, true, 0x9, b"ping-check");
            let (pong_op, pong_payload) = server_read_frame(&mut ws_stream);
            assert_eq!(pong_op, 0xA);
            assert_eq!(pong_payload, b"ping-check");

            let event = json!({"method": "Target.targetCreated", "params": {}}).to_string();
            server_write_frame(&mut ws_stream, true, 0x1, event.as_bytes());

            let targets_resp = json!({
                "id": req1_json["id"],
                "result": {
                    "targetInfos": [{"type": "page", "url": "https://music.youtube.com/"}]
                }
            })
            .to_string();
            server_write_frame(&mut ws_stream, true, 0x1, targets_resp.as_bytes());

            // Read Storage.getCookies, respond with fragmented (>200 byte) payload
            let (op2, req2) = server_read_frame(&mut ws_stream);
            assert_eq!(op2, 0x1);
            let req2_json: Value = serde_json::from_slice(&req2).unwrap();
            assert_eq!(req2_json["method"], "Storage.getCookies");

            let long_pad = "x".repeat(220);
            let cookies_resp = json!({
                "id": req2_json["id"],
                "result": {
                    "cookies": [
                        {"domain": ".youtube.com", "name": "SAPISID", "value": "sap_ws_ok", "expires": -1},
                        {"domain": ".youtube.com", "name": "VISITOR_INFO1_LIVE", "value": long_pad, "expires": -1}
                    ]
                }
            })
            .to_string();
            let bytes = cookies_resp.as_bytes();
            let split = bytes.len() / 2;
            server_write_frame(&mut ws_stream, false, 0x1, &bytes[..split]);
            server_write_frame(&mut ws_stream, true, 0x0, &bytes[split..]);

            // Read Browser.close
            let (op3, req3) = server_read_frame(&mut ws_stream);
            assert_eq!(op3, 0x1);
            let req3_json: Value = serde_json::from_slice(&req3).unwrap();
            assert_eq!(req3_json["method"], "Browser.close");
            let close_resp = json!({"id": req3_json["id"], "result": {}}).to_string();
            server_write_frame(&mut ws_stream, true, 0x1, close_resp.as_bytes());
        });

        let version = http_get_json(port, "/json/version").unwrap();
        let ws_path = extract_ws_path(version["webSocketDebuggerUrl"].as_str().unwrap()).unwrap();
        let mut cdp = CdpClient::connect(port, &ws_path).unwrap();

        let targets = cdp.call("Target.getTargets", json!({})).unwrap();
        assert!(has_music_page_target(&targets));

        let cookies_res = cdp.call("Storage.getCookies", json!({})).unwrap();
        let header = cdp_cookies_to_header(&cookies_res, 1_700_000_000).unwrap();
        assert!(header.contains("SAPISID=sap_ws_ok"));

        cdp.call("Browser.close", json!({})).unwrap();
        server.join().unwrap();
    }
}
