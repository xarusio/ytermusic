use std::{
    fs::OpenOptions,
    io::{self, BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use log::{info, warn};
use ytpapi2::{
    extract_sapisid, HeaderMap, HeaderName, HeaderValue, YoutubeMusicError, YoutubeMusicInstance,
    YT_USER_AGENT,
};

use crate::{consts::HEADER_TUTORIAL, utils::get_project_dirs};

static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedCookies {
    pub cookie_header: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAuthInput {
    pub cookie: String,
    pub user_agent: Option<String>,
    pub auth_user: Option<String>,
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn config_file_path() -> PathBuf {
    if let Some(dirs) = get_project_dirs() {
        dirs.config_dir().join("config.toml")
    } else {
        PathBuf::from("config.toml")
    }
}

pub fn headers_file_path() -> PathBuf {
    let local = PathBuf::from("headers.txt");
    if local.exists() {
        return local;
    }
    if let Some(dirs) = get_project_dirs() {
        let dir = dirs.config_dir();
        if let Err(e) = std::fs::create_dir_all(dir) {
            warn!("Can't create app directory {e} in `{}`", dir.display());
        }
        return dir.join("headers.txt");
    }
    local
}

pub fn read_header_file() -> Result<(String, PathBuf), (io::Error, PathBuf)> {
    let path = headers_file_path();
    match std::fs::read_to_string(&path) {
        Ok(s) => Ok((s, path)),
        Err(e) => Err((e, path)),
    }
}

pub fn read_account_id() -> Option<String> {
    let headers_path = headers_file_path();
    let parent = headers_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let account_path = parent.join("account_id.txt");
    std::fs::read_to_string(account_path).ok().and_then(|id| {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

fn write_secret_file(path: &Path, content: &str) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }

    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut file = opts.open(path)?;
    file.write_all(content.as_bytes())?;
    file.flush()?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(path, perms)?;
    }

    Ok(())
}

pub fn write_headers_file(
    path: &Path,
    cookie: &str,
    user_agent: Option<&str>,
    auth_user: Option<&str>,
) -> io::Result<()> {
    let ua = user_agent
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(YT_USER_AGENT);
    let mut content = format!("Cookie: {}\nUser-Agent: {}\n", cookie.trim(), ua);
    if let Some(auth_user) = auth_user.map(str::trim).filter(|s| !s.is_empty()) {
        content.push_str(&format!("X-Goog-AuthUser: {auth_user}\n"));
    }
    write_secret_file(path, &content)
}

#[allow(dead_code)]
pub fn write_account_id_file(headers_path: &Path, account_id: &str) -> io::Result<()> {
    let parent = headers_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let account_path = parent.join("account_id.txt");
    write_secret_file(&account_path, &format!("{}\n", account_id.trim()))
}

pub(crate) fn is_youtube_domain(domain: &str) -> bool {
    let lower = domain.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".youtube.com" | "youtube.com" | "music.youtube.com" | ".music.youtube.com"
    )
}

fn is_music_subdomain(domain: &str) -> bool {
    let lower = domain.trim().to_ascii_lowercase();
    matches!(lower.as_str(), "music.youtube.com" | ".music.youtube.com")
}

pub(crate) fn push_cookie(
    cookies: &mut Vec<(String, String, bool)>,
    domain: &str,
    name: String,
    value: String,
) {
    if name.is_empty() {
        return;
    }
    let music = is_music_subdomain(domain);
    if let Some(pos) = cookies
        .iter()
        .position(|(existing, _, _)| existing == &name)
    {
        if music && !cookies[pos].2 {
            cookies[pos] = (name, value, true);
        }
    } else {
        cookies.push((name, value, music));
    }
}

pub(crate) fn format_cookie_header(cookies: &[(String, String, bool)]) -> Option<String> {
    if cookies.is_empty() {
        return None;
    }
    let header = cookies
        .iter()
        .map(|(name, value, _)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("; ");
    if extract_sapisid(&header).is_some() && HeaderValue::from_str(&header).is_ok() {
        Some(header)
    } else {
        None
    }
}

pub fn parse_netscape_cookies(content: &str, now: u64) -> Option<String> {
    let mut cookies: Vec<(String, String, bool)> = Vec::new();
    for raw_line in content.lines() {
        let trimmed = raw_line.trim_end_matches('\r');
        if trimmed.trim().is_empty() {
            continue;
        }
        let line = if let Some(rest) = trimmed.strip_prefix("#HttpOnly_") {
            rest
        } else if trimmed.starts_with('#') {
            continue;
        } else {
            trimmed
        };

        let mut parts = line.splitn(7, '\t');
        let (
            Some(domain),
            Some(_flag),
            Some(_path),
            Some(_secure),
            Some(exp_str),
            Some(name),
            Some(value),
        ) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        )
        else {
            continue;
        };

        if !is_youtube_domain(domain) {
            continue;
        }

        let Some(exp_int) = exp_str.trim().split('.').next() else {
            continue;
        };
        let Ok(exp) = exp_int.parse::<u64>() else {
            continue;
        };
        if exp != 0 && exp < now {
            continue;
        }

        push_cookie(
            &mut cookies,
            domain,
            name.trim().to_string(),
            value.trim().to_string(),
        );
    }

    format_cookie_header(&cookies)
}

fn looks_like_netscape_cookies(raw: &str) -> bool {
    raw.lines().any(|line| {
        let l = line.trim_end_matches('\r');
        l.starts_with("# Netscape HTTP Cookie File")
            || l.starts_with("# HTTP Cookie File")
            || l.starts_with("#HttpOnly_")
            || l.split('\t').count() >= 7
    })
}

fn split_curl_tokens(input: &str) -> Vec<String> {
    let mut normalized = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if (c == '\\' || c == '^') && chars.peek() == Some(&'\r') {
            chars.next();
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            normalized.push(' ');
            continue;
        }
        if (c == '\\' || c == '^') && chars.peek() == Some(&'\n') {
            chars.next();
            normalized.push(' ');
            continue;
        }
        normalized.push(c);
    }

    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut iter = normalized.chars().peekable();

    while let Some(c) = iter.next() {
        if c.is_whitespace() {
            if in_token {
                tokens.push(std::mem::take(&mut current));
                in_token = false;
            }
            continue;
        }

        in_token = true;
        match c {
            '$' if iter.peek() == Some(&'\'') => {
                iter.next();
                while let Some(sc) = iter.next() {
                    if sc == '\'' {
                        break;
                    }
                    if sc == '\\' {
                        if let Some(esc) = iter.next() {
                            match esc {
                                'n' => current.push('\n'),
                                'r' => current.push('\r'),
                                't' => current.push('\t'),
                                other => current.push(other),
                            }
                        }
                    } else {
                        current.push(sc);
                    }
                }
            }
            '\'' => {
                for sc in iter.by_ref() {
                    if sc == '\'' {
                        break;
                    }
                    current.push(sc);
                }
            }
            '"' => {
                while let Some(dc) = iter.next() {
                    if dc == '"' {
                        break;
                    }
                    if dc == '\\' {
                        if let Some(esc) = iter.next() {
                            match esc {
                                '"' | '\\' | '$' | '`' => current.push(esc),
                                other => {
                                    current.push('\\');
                                    current.push(other);
                                }
                            }
                        }
                    } else {
                        current.push(dc);
                    }
                }
            }
            '\\' => {
                if let Some(esc) = iter.next() {
                    current.push(esc);
                }
            }
            '^' if iter.peek() == Some(&'"') => {
                iter.next();
                while let Some(dc) = iter.next() {
                    if dc == '\\' {
                        if iter.peek() == Some(&'^') {
                            iter.next();
                            if iter.peek() == Some(&'"') {
                                iter.next();
                                current.push('"');
                            } else {
                                current.push('^');
                            }
                        } else if iter.peek() == Some(&'"') {
                            iter.next();
                            current.push('"');
                        } else if let Some(esc) = iter.next() {
                            current.push('\\');
                            current.push(esc);
                        }
                    } else if dc == '^' {
                        if iter.peek() == Some(&'"') {
                            iter.next();
                            break;
                        }
                        if let Some(esc) = iter.next() {
                            current.push(esc);
                        }
                    } else {
                        current.push(dc);
                    }
                }
            }
            '^' => {
                if let Some(esc) = iter.next() {
                    current.push(esc);
                }
            }
            other => current.push(other),
        }
    }

    if in_token {
        tokens.push(current);
    }

    tokens
}

fn apply_curl_header(
    hdr: &str,
    cookie: &mut Option<String>,
    user_agent: &mut Option<String>,
    auth_user: &mut Option<String>,
) {
    if let Some((key, value)) = hdr.split_once(':') {
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "cookie" if !value.is_empty() => *cookie = Some(value.to_string()),
            "user-agent" if !value.is_empty() => *user_agent = Some(value.to_string()),
            "x-goog-authuser" if !value.is_empty() => *auth_user = Some(value.to_string()),
            _ => {}
        }
    }
}

fn parse_curl_command(raw: &str) -> Option<ParsedAuthInput> {
    let tokens = split_curl_tokens(raw);
    let first = tokens.first()?.trim();
    if !first.eq_ignore_ascii_case("curl") && !first.ends_with("/curl") {
        return None;
    }

    let mut cookie: Option<String> = None;
    let mut user_agent: Option<String> = None;
    let mut auth_user: Option<String> = None;

    let mut i = 1;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok == "-H" || tok == "--header" {
            if let Some(next) = tokens.get(i + 1) {
                apply_curl_header(next, &mut cookie, &mut user_agent, &mut auth_user);
                i += 2;
                continue;
            }
        } else if let Some(rest) = tok.strip_prefix("--header=") {
            apply_curl_header(rest, &mut cookie, &mut user_agent, &mut auth_user);
        } else if tok.len() > 2 && tok.starts_with("-H") {
            apply_curl_header(&tok[2..], &mut cookie, &mut user_agent, &mut auth_user);
        } else if tok == "-b" || tok == "--cookie" {
            if let Some(next) = tokens.get(i + 1) {
                let val = next.trim();
                if val.contains('=') {
                    cookie = Some(val.to_string());
                }
                i += 2;
                continue;
            }
        } else if let Some(rest) = tok.strip_prefix("--cookie=") {
            let val = rest.trim();
            if val.contains('=') {
                cookie = Some(val.to_string());
            }
        } else if tok.len() > 2 && tok.starts_with("-b") {
            let val = tok[2..].trim();
            if val.contains('=') {
                cookie = Some(val.to_string());
            }
        } else if tok == "-A" || tok == "--user-agent" {
            if let Some(next) = tokens.get(i + 1) {
                let val = next.trim();
                if !val.is_empty() {
                    user_agent = Some(val.to_string());
                }
                i += 2;
                continue;
            }
        } else if let Some(rest) = tok.strip_prefix("--user-agent=") {
            let val = rest.trim();
            if !val.is_empty() {
                user_agent = Some(val.to_string());
            }
        }
        i += 1;
    }

    let cookie = cookie?;
    Some(ParsedAuthInput {
        cookie,
        user_agent,
        auth_user,
    })
}

pub fn parse_auth_input(raw: &str) -> Result<ParsedAuthInput, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Input is empty.".to_string());
    }

    if looks_like_netscape_cookies(trimmed) {
        let cookie = parse_netscape_cookies(trimmed, now_unix()).ok_or_else(|| {
            "No valid logged-in YouTube Music cookies (SAPISID / __Secure-3PAPISID) found in Netscape cookies data."
                .to_string()
        })?;
        return Ok(ParsedAuthInput {
            cookie,
            user_agent: None,
            auth_user: None,
        });
    }

    if let Some(parsed) = parse_curl_command(trimmed) {
        validate_parsed_cookie(&parsed.cookie)?;
        return Ok(parsed);
    }

    let mut cookie: Option<String> = None;
    let mut user_agent: Option<String> = None;
    let mut auth_user: Option<String> = None;

    for line in trimmed.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some((key, value)) = line.split_once(':') {
            let key_clean = key.trim();
            if !key_clean.is_empty()
                && key_clean
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                let value = value.trim();
                match key_clean.to_ascii_lowercase().as_str() {
                    "cookie" if !value.is_empty() => cookie = Some(value.to_string()),
                    "user-agent" if !value.is_empty() => user_agent = Some(value.to_string()),
                    "x-goog-authuser" if !value.is_empty() => auth_user = Some(value.to_string()),
                    _ => {}
                }
            }
        }
    }

    let parsed = if let Some(cookie) = cookie {
        ParsedAuthInput {
            cookie,
            user_agent,
            auth_user,
        }
    } else {
        let bare = trimmed
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .skip_while(|l| l.eq_ignore_ascii_case("cookie") || l.eq_ignore_ascii_case("cookie:"))
            .collect::<Vec<_>>()
            .join(" ");
        ParsedAuthInput {
            cookie: bare,
            user_agent,
            auth_user,
        }
    };

    validate_parsed_cookie(&parsed.cookie)?;
    Ok(parsed)
}

fn validate_parsed_cookie(cookie: &str) -> Result<(), String> {
    if extract_sapisid(cookie).is_none() {
        return Err(
            "Cookie is missing `SAPISID` / `__Secure-3PAPISID`. Make sure you are signed in to music.youtube.com."
                .to_string(),
        );
    }
    if HeaderValue::from_str(cookie).is_err() {
        return Err("Cookie contains invalid HTTP header characters.".to_string());
    }
    Ok(())
}

fn rookie_candidates() -> &'static [&'static str] {
    #[cfg(target_os = "macos")]
    {
        &[
            "firefox",
            "chrome",
            "chromium",
            "brave",
            "edge",
            "vivaldi",
            "opera",
            "opera-gx",
            "librewolf",
            "arc",
            "safari",
        ]
    }
    #[cfg(not(target_os = "macos"))]
    {
        &[
            "firefox",
            "chrome",
            "chromium",
            "brave",
            "edge",
            "vivaldi",
            "opera",
            "opera-gx",
            "librewolf",
            "arc",
        ]
    }
}

fn ytdlp_candidates() -> &'static [&'static str] {
    #[cfg(target_os = "macos")]
    {
        &[
            "firefox", "chrome", "chromium", "brave", "edge", "vivaldi", "opera", "safari",
        ]
    }
    #[cfg(not(target_os = "macos"))]
    {
        &[
            "firefox", "chrome", "chromium", "brave", "edge", "vivaldi", "opera",
        ]
    }
}

fn extract_via_rookie(browser: &str) -> Result<ExtractedCookies, String> {
    let lower = browser.trim().to_ascii_lowercase();
    let domains = Some(vec!["youtube.com".to_string()]);
    let loaded = match lower.as_str() {
        "firefox" => rookie::firefox(domains),
        "chrome" => rookie::chrome(domains),
        "edge" => rookie::edge(domains),
        "opera" => rookie::opera(domains),
        "brave" => rookie::brave(domains),
        "vivaldi" => rookie::vivaldi(domains),
        "chromium" => rookie::chromium(domains),
        #[cfg(target_os = "macos")]
        "safari" => rookie::safari(domains),
        "arc" => rookie::arc(domains),
        "librewolf" => rookie::librewolf(domains),
        "opera-gx" | "opera_gx" => rookie::opera_gx(domains),
        #[cfg(target_os = "windows")]
        "internet_explorer" | "internet-explorer" | "ie" => rookie::internet_explorer(domains),
        #[cfg(target_os = "windows")]
        "octo_browser" | "octo-browser" => rookie::octo_browser(domains),
        other => return Err(format!("Unsupported browser `{other}` for rookie")),
    }
    .map_err(|e| format!("{lower}: {e}"))?;

    let now = now_unix();
    let mut cookies: Vec<(String, String, bool)> = Vec::new();
    for cookie in loaded {
        if !is_youtube_domain(&cookie.domain) {
            continue;
        }
        if cookie.expires.is_some_and(|e| e != 0 && e < now) {
            continue;
        }
        push_cookie(&mut cookies, &cookie.domain, cookie.name, cookie.value);
    }

    let Some(cookie_header) = format_cookie_header(&cookies) else {
        return Err(format!(
            "{lower}: no logged-in YouTube Music cookies (SAPISID / __Secure-3PAPISID) found"
        ));
    };

    Ok(ExtractedCookies {
        cookie_header,
        source: lower,
    })
}

fn is_ytdlp_available() -> bool {
    Command::new("yt-dlp")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn validate_browser_spec(spec: &str) -> Result<&str, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err("Browser name cannot be empty.".to_string());
    }
    if trimmed.starts_with('-') {
        return Err("Browser name cannot start with '-'.".to_string());
    }
    Ok(trimmed)
}

fn extract_via_ytdlp(browser_spec: &str) -> Result<ExtractedCookies, String> {
    let browser_spec = validate_browser_spec(browser_spec)?;

    let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_path = std::env::temp_dir().join(format!(
        "ytermusic-cookies-{}-{seq}.txt",
        std::process::id()
    ));
    {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        opts.open(&temp_path)
            .map_err(|e| format!("Failed to create temporary cookie file: {e}"))?;
    }
    let _guard = TempFileGuard(temp_path.clone());

    let output = Command::new("yt-dlp")
        .arg("--cookies-from-browser")
        .arg(browser_spec)
        .arg("--cookies")
        .arg(&temp_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Failed to run yt-dlp: {e}"))?;

    // yt-dlp writes the Netscape cookie file on exit even though it exits with code 2
    // because no URL is passed.
    if let Ok(content) = std::fs::read_to_string(&temp_path) {
        if let Some(cookie_header) = parse_netscape_cookies(&content, now_unix()) {
            return Ok(ExtractedCookies {
                cookie_header,
                source: format!("{browser_spec} (via yt-dlp)"),
            });
        }
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    let meaningful = |line: &&str| {
        let t = line.trim();
        !t.is_empty()
            && !t.contains("You must provide at least one URL")
            && !t.contains("Type yt-dlp --help")
    };
    let detail = stderr
        .lines()
        .filter(meaningful)
        .find(|l| l.contains("ERROR:"))
        .or_else(|| stderr.lines().rfind(meaningful))
        .map(str::trim)
        .unwrap_or("no logged-in YouTube Music cookies found");

    Err(format!("{browser_spec} (yt-dlp): {detail}"))
}

pub fn extract_browser_cookies(browser: Option<&str>) -> Result<ExtractedCookies, String> {
    let normalized = browser
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| !s.eq_ignore_ascii_case("auto") && !s.eq_ignore_ascii_case("all"));

    if let Some(spec) = normalized {
        let spec = validate_browser_spec(spec)?;
        if spec.contains(':') || spec.contains('+') {
            return extract_via_ytdlp(spec);
        }
        let rookie_err = match extract_via_rookie(spec) {
            Ok(extracted) => return Ok(extracted),
            Err(err) => err,
        };
        if is_ytdlp_available() {
            match extract_via_ytdlp(spec) {
                Ok(extracted) => return Ok(extracted),
                Err(ytdlp_err) => {
                    return Err(format!("{rookie_err}; fallback failed: {ytdlp_err}"));
                }
            }
        }
        return Err(rookie_err);
    }

    let mut errors = Vec::new();
    for candidate in rookie_candidates() {
        match extract_via_rookie(candidate) {
            Ok(extracted) => return Ok(extracted),
            Err(err) => errors.push(err),
        }
    }

    if is_ytdlp_available() {
        for candidate in ytdlp_candidates() {
            match extract_via_ytdlp(candidate) {
                Ok(extracted) => return Ok(extracted),
                Err(err) => errors.push(err),
            }
        }
    }

    Err(format!(
        "Could not find a logged-in YouTube Music session in any supported browser.\nTried: {}",
        errors.join(" | ")
    ))
}

pub async fn validate_auth(
    cookie: &str,
    user_agent: Option<&str>,
    auth_user: Option<&str>,
    account_id: Option<String>,
) -> ytpapi2::Result<()> {
    let mut headers = HeaderMap::new();
    let cookie_val =
        HeaderValue::from_str(cookie.trim()).map_err(|_| YoutubeMusicError::InvalidHeaders)?;
    headers.insert(ytpapi2::COOKIE, cookie_val);

    let ua_str = user_agent
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(YT_USER_AGENT);
    let ua_val = HeaderValue::from_str(ua_str).map_err(|_| YoutubeMusicError::InvalidHeaders)?;
    headers.insert(ytpapi2::USER_AGENT, ua_val);

    if let Some(auth_user) = auth_user.map(str::trim).filter(|s| !s.is_empty()) {
        let auth_val =
            HeaderValue::from_str(auth_user).map_err(|_| YoutubeMusicError::InvalidHeaders)?;
        headers.insert(HeaderName::from_static("x-goog-authuser"), auth_val);
    }

    YoutubeMusicInstance::new(headers, account_id)
        .await
        .map(|_| ())
}

pub(crate) fn validate_live_sync(parsed: &ParsedAuthInput) -> Result<(), (String, bool)> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| (format!("Failed to start async runtime: {e}"), false))?;
    let account_id = read_account_id();
    rt.block_on(validate_auth(
        &parsed.cookie,
        parsed.user_agent.as_deref(),
        parsed.auth_user.as_deref(),
        account_id,
    ))
    .map_err(|e| match e {
        YoutubeMusicError::NeedToLogin
        | YoutubeMusicError::NoCookieAttribute
        | YoutubeMusicError::NoSapsidInCookie
        | YoutubeMusicError::InvalidHeaders => (
            "YouTube Music rejected these cookies (not logged in or expired).".to_string(),
            false,
        ),
        YoutubeMusicError::RequestError(ref re) => (
            format!("Could not reach music.youtube.com to verify cookies ({re})."),
            true,
        ),
        other => (
            format!("Verification with YouTube Music returned an unexpected error: {other:?}"),
            true,
        ),
    })
}

fn prompt_line(prompt: &str) -> io::Result<String> {
    print!("{prompt}");
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    Ok(input.trim().to_string())
}

fn read_multiline_paste() -> io::Result<String> {
    println!(
        "Paste your Cookie header, raw headers block, Netscape cookies, or `Copy as cURL` command."
    );
    println!("Press Enter on an empty line when done:");
    let stdin = io::stdin();
    let mut lock = stdin.lock();
    let mut buffer = String::new();
    loop {
        let mut line = String::new();
        let bytes = lock.read_line(&mut line)?;
        if bytes == 0 {
            break;
        }
        if line.trim().is_empty() && !buffer.trim().is_empty() {
            break;
        }
        buffer.push_str(&line);
    }
    Ok(buffer)
}

pub(crate) fn confirm_save_despite_warning(msg: &str) -> bool {
    eprintln!("Warning: {msg}");
    if !io::stdin().is_terminal() {
        return false;
    }
    matches!(
        prompt_line("Save credentials anyway? [y/N]: ")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "y" | "yes"
    )
}

fn save_and_report(parsed: &ParsedAuthInput, source_desc: &str) -> Result<PathBuf, String> {
    let path = headers_file_path();
    write_headers_file(
        &path,
        &parsed.cookie,
        parsed.user_agent.as_deref(),
        parsed.auth_user.as_deref(),
    )
    .map_err(|e| format!("Failed to write `{}`: {e}", path.display()))?;

    info!("Saved credentials ({source_desc}) to {}", path.display());
    println!("Saved YouTube Music credentials ({source_desc}) to:");
    println!("  {}", path.display());
    println!(
        "Tip: You can also set `auto_cookies = \"auto\"` (or a browser name) under [global] in `{}`.",
        config_file_path().display()
    );
    println!(
        "     For brand accounts, place your account ID in `account_id.txt` next to `headers.txt`."
    );
    Ok(path)
}

pub fn run_import_cookies_command(path: &Path) -> Result<(), String> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("Could not read `{}`: {e}", path.display()))?;
    let parsed = parse_auth_input(&content)?;
    println!("Verifying imported credentials against music.youtube.com...");
    match validate_live_sync(&parsed) {
        Ok(()) => println!("Verified! Account session is valid."),
        Err((msg, can_save_offline)) => {
            if can_save_offline {
                if !confirm_save_despite_warning(&msg) {
                    return Err(msg);
                }
            } else {
                return Err(msg);
            }
        }
    }
    save_and_report(&parsed, &format!("imported from {}", path.display()))?;
    Ok(())
}

fn run_browser_login(browser_arg: Option<&str>) -> Result<(), String> {
    println!("Extracting YouTube Music cookies from browser...");
    let extracted = extract_browser_cookies(browser_arg)?;
    println!(
        "Found session cookies in {}. Verifying with music.youtube.com...",
        extracted.source
    );
    let parsed = ParsedAuthInput {
        cookie: extracted.cookie_header,
        user_agent: None,
        auth_user: None,
    };
    match validate_live_sync(&parsed) {
        Ok(()) => println!("Verified! Account session is valid."),
        Err((msg, can_save_offline)) => {
            if can_save_offline {
                if !confirm_save_despite_warning(&msg) {
                    return Err(msg);
                }
            } else {
                return Err(msg);
            }
        }
    }
    save_and_report(&parsed, &format!("browser: {}", extracted.source))?;
    Ok(())
}

fn run_window_login(preferred_browser: Option<&str>) -> Result<(), String> {
    let (parsed, source) = crate::cdp_login::login_via_browser_window(preferred_browser)?;
    save_and_report(&parsed, &source)?;
    Ok(())
}

fn run_profile_or_offer_window(browser_arg: Option<&str>) -> Result<(), String> {
    match run_browser_login(browser_arg) {
        Ok(()) => Ok(()),
        Err(err) if io::stdin().is_terminal() => {
            if err.contains("decrypt_encrypted_value") {
                eprintln!(
                    "Note: Modern Chrome/Edge on Windows uses App-Bound Encryption (v20), which blocks offline cookie reading."
                );
                eprintln!("      Do not run ytermusic with gsudo/Admin.");
            } else {
                eprintln!("Profile cookie extraction failed: {err}");
            }
            let open_win =
                prompt_line("Open a browser sign-in window instead? [Y/n]: ").unwrap_or_default();
            if matches!(open_win.to_ascii_lowercase().as_str(), "" | "y" | "yes") {
                run_window_login(browser_arg)
            } else {
                Err(err)
            }
        }
        Err(err) => Err(err),
    }
}

fn run_paste_login() -> Result<(), String> {
    println!();
    println!("How to copy your YouTube Music cookie:");
    println!(
        "  1. Open https://music.youtube.com in your browser and make sure you are signed in."
    );
    println!("  2. Press F12 (DevTools) -> open the Network tab -> reload the page (F5).");
    println!(
        "  3. Click the first `music.youtube.com` document request (or any `browse` request)."
    );
    println!("  4. Either:");
    println!(
        "     - Right-click the request -> Copy -> \"Copy as cURL\" (easiest in Chrome/Edge/Firefox), OR"
    );
    println!(
        "     - Under Request Headers, copy the `Cookie` value (in Firefox, toggle \"Raw\" first)."
    );
    println!("  5. Paste it below, then press Enter on an empty line.");
    println!();

    let raw = read_multiline_paste().map_err(|e| e.to_string())?;
    let parsed = parse_auth_input(&raw)?;
    println!("Verifying credentials against music.youtube.com...");
    match validate_live_sync(&parsed) {
        Ok(()) => println!("Verified! Account session is valid."),
        Err((msg, can_save_offline)) => {
            if can_save_offline {
                if !confirm_save_despite_warning(&msg) {
                    return Err(msg);
                }
            } else {
                return Err(msg);
            }
        }
    }
    save_and_report(&parsed, "pasted credentials")?;
    Ok(())
}

pub fn run_login_command(browser_arg: Option<String>) -> Result<(), String> {
    if let Some(browser) = browser_arg {
        let lower = browser.trim().to_ascii_lowercase();
        if matches!(lower.as_str(), "window" | "browser" | "interactive") {
            return run_window_login(None);
        }
        if matches!(lower.as_str(), "paste" | "manual" | "cookie") {
            return run_paste_login();
        }
        return run_profile_or_offer_window(Some(&browser));
    }

    if !io::stdin().is_terminal() {
        return Err(
            "Non-interactive terminal detected. Run `ytermusic --login window`, `ytermusic --login paste`, `ytermusic --login <browser>` (e.g. `firefox`, `chrome`, `auto`), or `ytermusic --import-cookies <file>`."
                .to_string(),
        );
    }

    println!("YTerMusic Authentication Setup");
    println!("------------------------------");
    println!(
        "  [1] Open a browser window to sign in (Recommended — works with Chrome/Edge on Windows)"
    );
    println!("  [2] Extract cookies from existing browser profile (Firefox / Linux / macOS)");
    println!("  [3] Import from a Netscape cookies.txt file");
    println!("  [4] Copy & paste your cookie manually (step-by-step guide)");
    println!("  [q] Cancel");

    let choice = prompt_line("Choose an option [1]: ").map_err(|e| e.to_string())?;
    match choice.to_ascii_lowercase().as_str() {
        "" | "1" => run_window_login(None),
        "2" => {
            let browser = prompt_line(
                "Browser name or yt-dlp profile (e.g. firefox, chrome, chrome:Profile 1) [Enter = auto]: ",
            )
            .map_err(|e| e.to_string())?;
            let arg = if browser.is_empty() {
                None
            } else {
                Some(browser)
            };
            run_profile_or_offer_window(arg.as_deref())
        }
        "3" => {
            let file_path = prompt_line("Path to cookies.txt: ").map_err(|e| e.to_string())?;
            if file_path.is_empty() {
                return Err("No file path provided.".to_string());
            }
            run_import_cookies_command(Path::new(&file_path))
        }
        "4" => run_paste_login(),
        "q" | "quit" | "cancel" => Err("Login cancelled.".to_string()),
        other => Err(format!("Unknown option `{other}`.")),
    }
}

pub fn run_first_run_setup() -> bool {
    let path = headers_file_path();
    if !io::stdin().is_terminal() {
        eprintln!(
            "No YouTube Music credentials found at `{}`.",
            path.display()
        );
        eprintln!("Authenticate easily using one of:");
        eprintln!("  ytermusic --login                   Open sign-in window or choose method");
        eprintln!("  ytermusic --login window            Sign in via Chrome/Edge/Brave window");
        eprintln!(
            "  ytermusic --login paste             Paste cookie / cURL with step-by-step guide"
        );
        eprintln!("  ytermusic --login <browser>         Extract cookies from browser profile");
        eprintln!("  ytermusic --import-cookies <file>   Import Netscape cookies.txt");
        eprintln!("  ytermusic --with-auto-cookies       Read browser cookies on launch");
        eprintln!("\n{HEADER_TUTORIAL}");
        return false;
    }

    println!(
        "No YouTube Music credentials found at `{}`.",
        path.display()
    );
    println!("Sign in to YouTube Music without DevTools:");
    println!("  - Press [Enter] to open a browser sign-in window (Recommended)");
    println!(
        "  - Or type `auto` or a browser name (e.g. `firefox`, `chrome`) to read existing cookies"
    );
    println!("  - Or type `import` (cookies.txt), `paste` (cookie / cURL guide), or `q` to quit");

    loop {
        let Ok(input) = prompt_line("Auth method [window]: ") else {
            return false;
        };
        let trimmed = input.trim();
        let lower = trimmed.to_ascii_lowercase();
        let res = match lower.as_str() {
            "q" | "quit" | "exit" => return false,
            "" | "window" | "browser" => run_window_login(None),
            "auto" => run_profile_or_offer_window(None),
            "import" => match prompt_line("Path to cookies.txt: ") {
                Ok(p) if !p.is_empty() => run_import_cookies_command(Path::new(&p)),
                _ => Err("No file path provided.".to_string()),
            },
            "paste" | "manual" | "cookie" => run_paste_login(),
            _ => run_profile_or_offer_window(Some(trimmed)),
        };

        match res {
            Ok(()) => return true,
            Err(err) => {
                eprintln!("Setup failed: {err}");
                let again = prompt_line("Try another method? [Y/n]: ").unwrap_or_default();
                if matches!(again.to_ascii_lowercase().as_str(), "n" | "no") {
                    return false;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_netscape_cookies_with_httponly_and_expiry() {
        let now = 1_700_000_000;
        let data = "\
# Netscape HTTP Cookie File
.example.com\tTRUE\t/\tTRUE\t1800000000\tOTHER\tignore
#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t1800000000\tHSID\thsid_val
.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tbase_sapisid
music.youtube.com\tFALSE\t/\tTRUE\t0\tSAPISID\tmusic_sapisid
.youtube.com\tTRUE\t/\tTRUE\t1600000000\tEXPIRED\told_val
.youtube.com\tTRUE\t/\tTRUE\t1800000000\tSID\tsid_val
";
        let header = parse_netscape_cookies(data, now).unwrap();
        assert!(header.contains("HSID=hsid_val"));
        assert!(header.contains("SAPISID=music_sapisid"));
        assert!(!header.contains("base_sapisid"));
        assert!(!header.contains("EXPIRED=old_val"));
        assert!(!header.contains("OTHER=ignore"));
        assert!(header.contains("SID=sid_val"));
    }

    #[test]
    fn parses_netscape_cookies_rejects_missing_sapisid_and_accepts_3papisid() {
        let now = 1_700_000_000;
        let missing = ".youtube.com\tTRUE\t/\tTRUE\t0\tSID\tsid_only\n";
        assert_eq!(parse_netscape_cookies(missing, now), None);

        let secure_only = ".youtube.com\tTRUE\t/\tTRUE\t0\t__Secure-3PAPISID\tsec_val\n";
        assert_eq!(
            parse_netscape_cookies(secure_only, now).as_deref(),
            Some("__Secure-3PAPISID=sec_val")
        );
    }

    #[test]
    fn parses_curl_headers_and_cookie_flag() {
        let curl_firefox = r#"curl 'https://music.youtube.com/' \
  -H 'User-Agent: CustomBrowser/1.0' \
  -H 'Cookie: SID=s1; SAPISID=sap123' \
  -H 'X-Goog-AuthUser: 1'"#;
        let parsed = parse_auth_input(curl_firefox).unwrap();
        assert_eq!(parsed.cookie, "SID=s1; SAPISID=sap123");
        assert_eq!(parsed.user_agent.as_deref(), Some("CustomBrowser/1.0"));
        assert_eq!(parsed.auth_user.as_deref(), Some("1"));

        let curl_chrome =
            "curl 'https://music.youtube.com/' -b 'HSID=h1; __Secure-3PAPISID=sec999'";
        let parsed2 = parse_auth_input(curl_chrome).unwrap();
        assert_eq!(parsed2.cookie, "HSID=h1; __Secure-3PAPISID=sec999");
        assert_eq!(parsed2.user_agent, None);
    }

    #[test]
    fn parses_windows_curl_cmd_and_two_line_chrome_cookie() {
        let curl_cmd = "curl ^\"https://music.youtube.com/^\" ^\r\n  -H ^\"cookie: SID=1; SAPISID=win123^\" ^\r\n  -H ^\"user-agent: Mozilla/5.0^\"";
        let parsed = parse_auth_input(curl_cmd).unwrap();
        assert_eq!(parsed.cookie, "SID=1; SAPISID=win123");
        assert_eq!(parsed.user_agent.as_deref(), Some("Mozilla/5.0"));

        let chrome_row = "cookie\r\nSID=1; SAPISID=abc\r\n";
        let parsed_row = parse_auth_input(chrome_row).unwrap();
        assert_eq!(parsed_row.cookie, "SID=1; SAPISID=abc");
    }

    #[test]
    fn parses_raw_headers_crlf_and_bare_cookies() {
        let raw_headers =
            "Cookie: SID=abc; SAPISID=def\r\nUser-Agent: MyAgent/2.0\r\nX-Goog-AuthUser: 2\r\n";
        let parsed = parse_auth_input(raw_headers).unwrap();
        assert_eq!(parsed.cookie, "SID=abc; SAPISID=def");
        assert_eq!(parsed.user_agent.as_deref(), Some("MyAgent/2.0"));
        assert_eq!(parsed.auth_user.as_deref(), Some("2"));

        let bare = "SID=abc; SAPISID=bare123";
        let parsed_bare = parse_auth_input(bare).unwrap();
        assert_eq!(parsed_bare.cookie, bare);
        assert_eq!(parsed_bare.user_agent, None);

        assert!(parse_auth_input("SID=abc; HSID=nosapisid").is_err());
    }

    #[test]
    fn write_headers_file_round_trips_and_sets_permissions() {
        let dir = std::env::temp_dir().join(format!("ytermusic-auth-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("headers.txt");

        write_headers_file(&path, "SID=1; SAPISID=2", None, Some("1")).unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        let headers = ytpapi2::parse_headers_str(&content).unwrap();
        assert_eq!(headers.get(ytpapi2::COOKIE).unwrap(), "SID=1; SAPISID=2");
        assert_eq!(headers.get(ytpapi2::USER_AGENT).unwrap(), YT_USER_AGENT);
        assert_eq!(headers.get("x-goog-authuser").unwrap(), "1");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_browser_spec_against_option_injection() {
        assert!(validate_browser_spec("--exec=bad").is_err());
        assert!(validate_browser_spec("-v").is_err());
        assert!(validate_browser_spec("   ").is_err());
        assert_eq!(
            validate_browser_spec("  chrome:Profile 1 ").unwrap(),
            "chrome:Profile 1"
        );
    }
}
