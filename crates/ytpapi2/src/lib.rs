use std::{
    path::Path,
    string::FromUtf8Error,
    time::{SystemTime, UNIX_EPOCH},
};

use json_extractor::{
    extract_lyrics, extract_lyrics_browse_id, extract_playlist_info, extract_watch_playlist,
    from_json, get_continuation, get_playlist, get_playlist_search, get_video,
    get_video_from_album, Continuation,
};
use log::{debug, error, trace};
pub use reqwest::header::HeaderMap;
pub use reqwest::header::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};
use string_utils::StringUtils;

mod json_extractor;
mod string_utils;

pub use json_extractor::{Lyrics, YoutubeMusicVideoRef};

pub const YT_USER_AGENT: &str =
    "Mozilla/5.0 (X11; Ubuntu; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0";

pub type Result<T> = std::result::Result<T, YoutubeMusicError>;

const YTM_DOMAIN: &str = "https://music.youtube.com";

pub fn extract_sapisid(cookies: &str) -> Option<&str> {
    let mut secure_3p = None;
    for part in cookies.split(';') {
        let Some((name, value)) = part.trim().split_once('=') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        if name == "SAPISID" {
            return Some(value);
        }
        if name == "__Secure-3PAPISID" && secure_3p.is_none() {
            secure_3p = Some(value);
        }
    }
    secure_3p
}

#[cfg(test)]
fn get_headers() -> HeaderMap {
    let file = std::fs::read_to_string("../headers.txt").unwrap();
    parse_headers_str(&file).unwrap()
}

#[cfg(test)]
fn get_account_id() -> Option<String> {
    let file = std::fs::read_to_string("../account_id.txt").unwrap();
    std::fs::read_to_string(file).ok()
}

#[test]
fn advanced_like() {
    use tokio::runtime::Runtime;
    Runtime::new().unwrap().block_on(async {
        let ytm = YoutubeMusicInstance::new(get_headers(), get_account_id())
            .await
            .unwrap();
        println!("{}", ytm.compute_sapi_hash());
        let search = ytm
            .get_library(&Endpoint::MusicLibraryLanding, 0)
            .await
            .unwrap();
        assert!(!search.is_empty());
        println!("{:?}", search[1]);
        println!("{:?}", ytm.get_playlist(&search[1], 0).await.unwrap());
    });
}

#[test]
fn advanced_test() {
    use tokio::runtime::Runtime;
    Runtime::new().unwrap().block_on(async {
        let ytm = YoutubeMusicInstance::new(get_headers(), get_account_id())
            .await
            .unwrap();
        let search = ytm.search("j'ai la danse qui va avec", 0).await.unwrap();
        assert!(!search.videos.is_empty());
        assert!(!search.playlists.is_empty());
        let playlist_contents = ytm.get_playlist(&search.playlists[1], 0).await.unwrap();
        println!("{:?}", playlist_contents);
    });
}

#[test]
fn home_test() {
    use tokio::runtime::Runtime;
    Runtime::new().unwrap().block_on(async {
        let ytm = YoutubeMusicInstance::new(get_headers(), get_account_id())
            .await
            .unwrap();
        let search = ytm.get_home(0).await.unwrap();
        println!("{:?}", search.playlists);
        assert!(!search.playlists.is_empty());
        let playlist_contents = ytm.get_playlist(&search.playlists[0], 0).await.unwrap();
        println!("{:?}", playlist_contents);
    });
}

#[derive(Debug, Clone, PartialOrd, Eq, Ord, PartialEq, Hash, Serialize, Deserialize)]
pub struct YoutubeMusicPlaylistRef {
    pub name: String,
    pub subtitle: String,
    pub browse_id: String,
}

pub struct YoutubeMusicInstance {
    sapisid: String,
    innertube_api_key: String,
    client_version: String,
    cookies: String,
    account_id: Option<String>,
    client: reqwest::Client,
}

pub fn parse_headers_str(content: &str) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    for header in content.lines() {
        let header = header.trim();
        if header.is_empty() {
            continue;
        }
        if let Some((key, value)) = header.split_once(':') {
            let value = value.trim();
            let header_name = match key.trim().to_ascii_lowercase().as_str() {
                "cookie" => reqwest::header::COOKIE,
                "user-agent" => reqwest::header::USER_AGENT,
                "x-goog-authuser" => HeaderName::from_static("x-goog-authuser"),
                _ => {
                    #[cfg(test)]
                    println!("Unknown header key: {key}");
                    continue;
                }
            };
            let header_value =
                HeaderValue::from_str(value).map_err(|_| YoutubeMusicError::InvalidHeaders)?;
            headers.insert(header_name, header_value);
        }
    }
    if !headers.contains_key(reqwest::header::COOKIE) {
        return Err(YoutubeMusicError::InvalidHeaders);
    }
    if !headers.contains_key(reqwest::header::USER_AGENT) {
        headers.insert(reqwest::header::USER_AGENT, YT_USER_AGENT.parse().unwrap());
    }
    Ok(headers)
}

fn read_account_id_near(path: &Path) -> Option<String> {
    let parent = path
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

impl YoutubeMusicInstance {
    pub async fn from_header_file(path: &Path) -> Result<Self> {
        let content = tokio::fs::read_to_string(path)
            .await
            .map_err(YoutubeMusicError::IoError)?;
        let headers = parse_headers_str(&content)?;
        let account_id = read_account_id_near(path);
        Self::new(headers, account_id).await
    }

    pub async fn new(headers: HeaderMap, account_id: Option<String>) -> Result<Self> {
        trace!("Creating new YoutubeMusicInstance");
        let rest_client = reqwest::ClientBuilder::default()
            .default_headers(headers.clone())
            .build()
            .map_err(YoutubeMusicError::RequestError)?;
        trace!("Fetching YoutubeMusic homepage");
        let response: String = rest_client
            .get(YTM_DOMAIN)
            .headers(headers.clone())
            .send()
            .await
            .map_err(YoutubeMusicError::RequestError)?
            .text()
            .await
            .map_err(YoutubeMusicError::RequestError)?;
        trace!("Fetched");

        if response.contains("<base href=\"https://accounts.google.com/v3/signin/\">")
            || response.contains("<base href=\"https://consent.youtube.com/\">")
        {
            error!("Need to login");
            return Err(YoutubeMusicError::NeedToLogin);
        }
        trace!("Parsing cookies");
        let cookies = headers
            .get("Cookie")
            .ok_or(YoutubeMusicError::NoCookieAttribute)?;
        let cookies_bytes = cookies.as_bytes();
        let cookies = String::from_utf8(cookies_bytes.to_vec())
            .map_err(YoutubeMusicError::InvalidCookie)?
            .to_string();
        let sapisid = extract_sapisid(&cookies).ok_or(YoutubeMusicError::NoSapsidInCookie)?;
        trace!("Cookies parsed");
        let innertube_api_key = response
            .between("INNERTUBE_API_KEY\":\"", "\"")
            .ok_or_else(|| YoutubeMusicError::CantFindInnerTubeApiKey(response.to_string()))?;
        trace!("Innertube API key: {}", innertube_api_key);
        let client_version = response
            .between("INNERTUBE_CLIENT_VERSION\":\"", "\"")
            .ok_or_else(|| {
                YoutubeMusicError::CantFindInnerTubeClientVersion(response.to_string())
            })?;
        trace!("Innertube client version: {}", client_version);
        // New file for brand accounts, maybe put it in config or headers.txt is better but more complex.
        trace!("account id {:?}", account_id);
        Ok(Self {
            sapisid: sapisid.to_string(),
            innertube_api_key: innertube_api_key.to_string(),
            client_version: client_version.to_string(),
            cookies,
            account_id,
            client: rest_client,
        })
    }
    fn compute_sapi_hash(&self) -> String {
        let start = SystemTime::now();
        let since_the_epoch = start
            .duration_since(UNIX_EPOCH)
            .expect("Time went backwards");
        let timestamp = since_the_epoch.as_secs();
        let mut hasher = Sha1::new();
        hasher.update(format!("{timestamp} {} {YTM_DOMAIN}", self.sapisid));
        let result = hasher.finalize();
        let mut hex = String::with_capacity(40);
        for byte in result {
            hex.push_str(&format!("{byte:02x}"));
        }
        trace!("Computed SAPI Hash{timestamp}_{hex}");
        format!("{timestamp}_{hex}")
    }
    async fn browse_continuation(
        &self,
        continuation: &Continuation,
        continuations: bool,
    ) -> Result<(Value, Vec<Continuation>)> {
        let playlist_json: Value =
            serde_json::from_str(&self.browse_continuation_raw(continuation).await?)
                .map_err(YoutubeMusicError::SerdeJson)?;
        debug!("Browse continuation response: {playlist_json}");
        if playlist_json.get("error").is_some() {
            error!("Error in browse_continuation");
            error!("{:?}", playlist_json);
            return Err(YoutubeMusicError::YoutubeMusicError(playlist_json));
        }
        let continuation = if continuations {
            from_json(&playlist_json, get_continuation)?
        } else {
            Vec::new()
        };
        Ok((playlist_json, continuation))
    }
    async fn browse_continuation_raw(
        &self,
        Continuation {
            continuation,
            click_tracking_params,
        }: &Continuation,
    ) -> Result<String> {
        trace!("Browse continuation {continuation}");
        let url = format!(
            "https://music.youtube.com/youtubei/v1/browse?ctoken={continuation}&continuation={continuation}&type=next&itct={click_tracking_params}&key={}&prettyPrint=false",
            self.innertube_api_key
        );
        // let body = format!(
        //     r#"{{"context":{{"client":{{"clientName":"WEB_REMIX","clientVersion":"{}"}}}}}}"#,
        //     self.client_version
        // );
        let body = match &self.account_id {
            Some(id) => format!(
                r#"{{"context":{{"client":{{"clientName":"WEB_REMIX","clientVersion":"{}"}},"user":{{"onBehalfOfUser":"{id}"}}}}}}"#,
                self.client_version
            ),
            None => format!(
                r#"{{"context":{{"client":{{"clientName":"WEB_REMIX","clientVersion":"{}"}}}}}}"#,
                self.client_version
            ),
        };
        self.client
            .post(&url)
            .header("Content-Type", "application/json")
            .header(
                "Authorization",
                format!("SAPISIDHASH {}", self.compute_sapi_hash()),
            )
            .header("X-Origin", "https://music.youtube.com")
            .header("Cookie", &self.cookies)
            .body(body)
            .send()
            .await
            .map_err(YoutubeMusicError::RequestError)?
            .text()
            .await
            .map_err(YoutubeMusicError::RequestError)
    }
    async fn browse_raw(
        &self,
        endpoint_route: &str,
        endpoint_key: &str,
        endpoint_param: &str,
    ) -> Result<String> {
        trace!("Browse {endpoint_route}");
        let url = format!(
            "https://music.youtube.com/youtubei/v1/{endpoint_route}?key={}&prettyPrint=false",
            self.innertube_api_key
        );
        let body = match &self.account_id {
            Some(id) => format!(
                r#"{{"context":{{"client":{{"clientName":"WEB_REMIX","clientVersion":"{}"}},"user":{{"onBehalfOfUser":"{id}"}}}},"{endpoint_key}":"{endpoint_param}"}}"#,
                self.client_version
            ),
            None => format!(
                r#"{{"context":{{"client":{{"clientName":"WEB_REMIX","clientVersion":"{}"}}}},"{endpoint_key}":"{endpoint_param}"}}"#,
                self.client_version
            ),
        };
        self.client
            .post(&url)
            .header("Content-Type", "application/json")
            .header(
                "Authorization",
                format!("SAPISIDHASH {}", self.compute_sapi_hash()),
            )
            .header("X-Origin", "https://music.youtube.com")
            .header("Cookie", &self.cookies)
            .body(body)
            .send()
            .await
            .map_err(YoutubeMusicError::RequestError)?
            .text()
            .await
            .map_err(YoutubeMusicError::RequestError)
    }
    async fn browse(
        &self,
        endpoint: &Endpoint,
        continuations: bool,
    ) -> Result<(serde_json::Value, Vec<Continuation>)> {
        let playlist_json: Value = serde_json::from_str(
            &self
                .browse_raw(
                    &endpoint.get_route(),
                    &endpoint.get_key(),
                    &endpoint.get_param(),
                )
                .await?,
        )
        .map_err(YoutubeMusicError::SerdeJson)?;
        debug!("Browse response: {playlist_json}");
        if playlist_json.get("error").is_some() {
            error!("Error in browse ({endpoint:?})");
            error!("{:?}", playlist_json);
            return Err(YoutubeMusicError::YoutubeMusicError(playlist_json));
        }
        let continuation = if continuations {
            from_json(&playlist_json, get_continuation)?
        } else {
            Vec::new()
        };
        Ok((playlist_json, continuation))
    }
    pub async fn get_library(
        &self,
        endpoint: &Endpoint,
        mut n_continuations: usize,
    ) -> Result<Vec<YoutubeMusicPlaylistRef>> {
        let (library_json, mut continuations) = self.browse(endpoint, n_continuations > 0).await?;
        trace!("Fetched library");
        debug!("Library response: {library_json}");
        debug!("Continuations: {continuations:?}");
        let mut library = from_json(&library_json, get_playlist)?;
        debug!("Library: {library:?}");
        while let Some(continuation) = continuations.pop() {
            n_continuations -= 1;
            trace!("Fetching continuation {continuation:?} ({endpoint:?})");
            let (library_json, new_continuations) = self
                .browse_continuation(&continuation, (n_continuations - 1) > 0)
                .await?;
            debug!("Library response: {library_json}");
            continuations.extend(new_continuations);
            let new_library = from_json(&library_json, get_playlist)?;
            trace!("Fetched {} playlists", new_library.len());
            debug!("Library response: {library_json}");
            library.extend(new_library);
            if n_continuations == 0 {
                break;
            }
        }

        Ok(library)
    }
    pub async fn get_playlist(
        &self,
        playlist: &YoutubeMusicPlaylistRef,
        n_continuations: usize,
    ) -> Result<Vec<YoutubeMusicVideoRef>> {
        self.get_playlist_raw(&playlist.browse_id, n_continuations)
            .await
    }
    pub async fn get_playlist_raw(
        &self,
        playlist_id: &str,
        mut n_continuations: usize,
    ) -> Result<Vec<YoutubeMusicVideoRef>> {
        let (playlist_json, mut continuations) = self
            .browse(
                &Endpoint::Playlist(playlist_id.to_string()),
                n_continuations > 0,
            )
            .await?;
        trace!("Fetched playlist");
        debug!("Playlist response: {playlist_json}");
        debug!("Continuations: {continuations:?}");
        let mut videos = parse_playlist(&playlist_json)?;

        debug!("Videos: {videos:?}");

        while let Some(continuation) = continuations.pop() {
            n_continuations -= 1;
            trace!("Fetching continuation {continuation:?}");
            let (playlist_json, new_continuations) = self
                .browse_continuation(&continuation, (n_continuations - 1) > 0)
                .await?;
            debug!("Playlist response: {playlist_json}");
            continuations.extend(new_continuations);
            let new_videos = parse_playlist(&playlist_json)?;
            trace!("Fetched {} videos", new_videos.len());
            debug!("Playlist response: {playlist_json}");
            videos.extend(new_videos);
            if n_continuations == 0 {
                break;
            }
        }

        Ok(videos)
    }
    pub async fn search(
        &self,
        search_query: &str,
        mut n_continuations: usize,
    ) -> Result<SearchResults> {
        let (search_json, mut continuations) = self
            .browse(&Endpoint::Search(search_query.to_string()), false)
            .await?;
        debug!("Search response: {search_json}");
        let mut videos = from_json(&search_json, get_video)?;
        debug!("Videos: {videos:?}");
        let mut playlists = from_json(&search_json, get_playlist_search)?;
        debug!("Playlists: {playlists:?}");

        while let Some(continuation) = continuations.pop() {
            n_continuations -= 1;
            trace!("Fetching continuation {continuation:?}");
            let (search_json, new_continuations) =
                self.browse_continuation(&continuation, false).await?;
            trace!("Search response: {search_json}");
            continuations.extend(new_continuations);
            let new_videos = from_json(&search_json, get_video)?;
            debug!("Videos: {videos:?}");
            let new_playlists = from_json(&search_json, get_playlist_search)?;
            debug!("Playlists: {playlists:?}");
            videos.extend(new_videos);
            playlists.extend(new_playlists);
            if n_continuations == 0 {
                break;
            }
        }

        Ok(SearchResults { videos, playlists })
    }

    pub async fn get_home(&self, mut n_continuations: usize) -> Result<SearchResults> {
        let (home_json, mut continuations) = self
            .browse(&Endpoint::MusicHome, n_continuations > 0)
            .await?;
        debug!("Home response: {home_json}");
        let mut videos = from_json(&home_json, get_video)?;
        debug!("Videos: {videos:?}");
        let mut playlists = from_json(&home_json, get_playlist)?;
        debug!("Playlists: {playlists:?}");

        while let Some(continuation) = continuations.pop() {
            n_continuations -= 1;
            trace!("Fetching continuation {continuation:?}");
            let (home_json, new_continuations) = self
                .browse_continuation(&continuation, n_continuations > 0)
                .await?;
            debug!("Home response: {home_json}");
            continuations.extend(new_continuations);
            let new_videos = from_json(&home_json, get_video)?;
            debug!("Videos: {videos:?}");
            let new_playlists = from_json(&home_json, get_playlist)?;
            debug!("Playlists: {playlists:?}");
            videos.extend(new_videos);
            playlists.extend(new_playlists);
            if n_continuations == 0 {
                break;
            }
        }
        Ok(SearchResults { playlists, videos })
    }

    async fn post_innertube(&self, route: &str, body: &Value) -> Result<Value> {
        trace!("Innertube POST {route}");
        let url = format!(
            "{YTM_DOMAIN}/youtubei/v1/{route}?key={}&prettyPrint=false",
            self.innertube_api_key
        );
        let response = self
            .client
            .post(&url)
            .header("Content-Type", "application/json")
            .header(
                "Authorization",
                format!("SAPISIDHASH {}", self.compute_sapi_hash()),
            )
            .header("X-Origin", YTM_DOMAIN)
            .header("Cookie", &self.cookies)
            .body(body.to_string())
            .send()
            .await
            .map_err(YoutubeMusicError::RequestError)?;

        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(YoutubeMusicError::RequestError)?;
        parse_innertube_response(route, status, &text)
    }

    pub async fn rate_song(&self, video_id: &str, status: LikeStatus) -> Result<()> {
        let body = build_rate_song_body(&self.client_version, self.account_id.as_deref(), video_id);
        self.post_innertube(status.route(), &body).await?;
        Ok(())
    }

    pub async fn get_watch_playlist(
        &self,
        video_id: &str,
        limit: usize,
    ) -> Result<Vec<YoutubeMusicVideoRef>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let body =
            build_watch_playlist_body(&self.client_version, self.account_id.as_deref(), video_id);
        let json = self.post_innertube("next", &body).await?;
        Ok(extract_watch_playlist(&json, video_id, limit))
    }

    pub async fn get_lyrics(&self, video_id: &str) -> Result<Option<Lyrics>> {
        let next_body = build_next_body(&self.client_version, self.account_id.as_deref(), video_id);
        let next_json = self.post_innertube("next", &next_body).await?;
        let Some(browse_id) = extract_lyrics_browse_id(&next_json) else {
            return Ok(None);
        };
        let browse_body =
            build_browse_body(&self.client_version, self.account_id.as_deref(), &browse_id);
        let browse_json = self.post_innertube("browse", &browse_body).await?;
        Ok(extract_lyrics(&browse_json))
    }

    pub async fn add_to_playlist(&self, playlist_id: &str, video_id: &str) -> Result<()> {
        let normalized = normalize_playlist_id(playlist_id);
        if normalized.is_empty() {
            return Err(YoutubeMusicError::Other(
                "Playlist ID cannot be empty".to_string(),
            ));
        }
        let body = build_add_to_playlist_body(
            &self.client_version,
            self.account_id.as_deref(),
            normalized,
            video_id,
        );
        let json = self.post_innertube("browse/edit_playlist", &body).await?;
        if json.get("status").and_then(Value::as_str) == Some("STATUS_FAILED") {
            error!("Error in add_to_playlist: {json:?}");
            return Err(YoutubeMusicError::YoutubeMusicError(json));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LikeStatus {
    Like,
    Dislike,
    Indifferent,
}

impl LikeStatus {
    fn route(self) -> &'static str {
        match self {
            LikeStatus::Like => "like/like",
            LikeStatus::Dislike => "like/dislike",
            LikeStatus::Indifferent => "like/removelike",
        }
    }
}

pub fn normalize_playlist_id(browse_id: &str) -> &str {
    let trimmed = browse_id.trim();
    trimmed.strip_prefix("VL").unwrap_or(trimmed)
}

pub fn is_editable_playlist_id(browse_id: &str) -> bool {
    let id = normalize_playlist_id(browse_id);
    id.starts_with("PL") && id.len() > 2 && !id.chars().any(char::is_whitespace)
}

fn build_context(client_version: &str, account_id: Option<&str>) -> Value {
    let mut context = serde_json::json!({
        "client": {
            "clientName": "WEB_REMIX",
            "clientVersion": client_version,
        }
    });
    if let Some(id) = account_id.filter(|id| !id.is_empty()) {
        context["user"] = serde_json::json!({
            "onBehalfOfUser": id,
        });
    }
    context
}

fn build_rate_song_body(client_version: &str, account_id: Option<&str>, video_id: &str) -> Value {
    serde_json::json!({
        "context": build_context(client_version, account_id),
        "target": {
            "videoId": video_id,
        }
    })
}

fn build_watch_playlist_body(
    client_version: &str,
    account_id: Option<&str>,
    video_id: &str,
) -> Value {
    serde_json::json!({
        "context": build_context(client_version, account_id),
        "videoId": video_id,
        "playlistId": format!("RDAMVM{video_id}"),
        "isAudioOnly": true,
        "enablePersistentPlaylistPanel": true,
    })
}

fn build_next_body(client_version: &str, account_id: Option<&str>, video_id: &str) -> Value {
    serde_json::json!({
        "context": build_context(client_version, account_id),
        "videoId": video_id,
    })
}

fn build_browse_body(client_version: &str, account_id: Option<&str>, browse_id: &str) -> Value {
    serde_json::json!({
        "context": build_context(client_version, account_id),
        "browseId": browse_id,
    })
}

fn build_add_to_playlist_body(
    client_version: &str,
    account_id: Option<&str>,
    playlist_id: &str,
    video_id: &str,
) -> Value {
    serde_json::json!({
        "context": build_context(client_version, account_id),
        "playlistId": normalize_playlist_id(playlist_id),
        "actions": [
            {
                "action": "ACTION_ADD_VIDEO",
                "addedVideoId": video_id,
            }
        ]
    })
}

fn parse_innertube_response(route: &str, status: reqwest::StatusCode, text: &str) -> Result<Value> {
    if !status.is_success() {
        if let Ok(json) = serde_json::from_str::<Value>(text) {
            if json.get("error").is_some() {
                error!("Error in POST {route} (HTTP {status}): {json:?}");
                return Err(YoutubeMusicError::YoutubeMusicError(json));
            }
        }
        error!("HTTP error in POST {route}: {status} - {text}");
        return Err(YoutubeMusicError::Other(format!(
            "HTTP {status} from {route}: {text}"
        )));
    }
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    let json: Value = serde_json::from_str(text).map_err(YoutubeMusicError::SerdeJson)?;
    debug!("POST {route} response: {json}");
    if json.get("error").is_some() {
        error!("Error in POST {route}: {json:?}");
        return Err(YoutubeMusicError::YoutubeMusicError(json));
    }
    Ok(json)
}

fn parse_playlist(playlist_json: &Value) -> Result<Vec<YoutubeMusicVideoRef>> {
    let mut videos = from_json(playlist_json, get_video)?;
    let info = extract_playlist_info(playlist_json);
    for mut video in from_json(playlist_json, get_video_from_album)? {
        if videos.iter().any(|x| x.video_id == video.video_id) {
            continue;
        }
        if let Some((title, artist)) = info.as_ref() {
            if video.album.is_empty() {
                video.album = title.to_string();
            }
            if video.author.is_empty() {
                video.author = artist.to_string();
            }
        }
        videos.push(video);
    }
    Ok(videos)
}

#[derive(Debug, Clone, PartialOrd, Eq, Ord, PartialEq, Hash)]
pub struct SearchResults {
    pub videos: Vec<YoutubeMusicVideoRef>,
    pub playlists: Vec<YoutubeMusicPlaylistRef>,
}

#[derive(Debug, Clone, PartialOrd, Eq, Ord, PartialEq, Hash)]
pub enum Endpoint {
    MusicLikedPlaylists,
    MusicHome,
    MusicLibraryLanding,
    Playlist(String),
    Search(String),
}

impl Endpoint {
    fn get_key(&self) -> String {
        match self {
            Endpoint::MusicLikedPlaylists => "browseId".to_owned(),
            Endpoint::MusicLibraryLanding => "browseId".to_owned(),
            Endpoint::Playlist(_) => "browseId".to_owned(),
            Endpoint::MusicHome => "browseId".to_owned(),
            Endpoint::Search(_) => "query".to_owned(),
        }
    }
    fn get_param(&self) -> String {
        match self {
            Endpoint::MusicLikedPlaylists => "FEmusic_liked_playlists".to_owned(),
            Endpoint::MusicLibraryLanding => "FEmusic_library_landing".to_owned(),
            Endpoint::Playlist(id) => id.to_owned(),
            Endpoint::Search(query) => query.to_owned(),
            Endpoint::MusicHome => "FEmusic_home".to_owned(),
        }
    }
    fn get_route(&self) -> String {
        match self {
            Endpoint::MusicLikedPlaylists => "browse".to_owned(),
            Endpoint::MusicLibraryLanding => "browse".to_owned(),
            Endpoint::Playlist(_) => "browse".to_owned(),
            Endpoint::Search(_) => "search".to_owned(),
            Endpoint::MusicHome => "browse".to_owned(),
        }
    }
}

#[derive(Debug)]
pub enum YoutubeMusicError {
    RequestError(reqwest::Error),
    Other(String),
    NoCookieAttribute,
    NoSapsidInCookie,
    InvalidCookie(FromUtf8Error),
    NeedToLogin,
    CantFindInnerTubeApiKey(String),
    CantFindInnerTubeClientVersion(String),
    CantFindVisitorData(String),
    SerdeJson(serde_json::Error),
    IoError(std::io::Error),
    YoutubeMusicError(Value),
    InvalidHeaders,
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn extract_sapisid_handles_middle_last_and_secure_fallback() {
        assert_eq!(
            extract_sapisid("SID=abc; SAPISID=mid123/xyz; HSID=def"),
            Some("mid123/xyz")
        );
        assert_eq!(
            extract_sapisid("SID=abc; SAPISID=last_no_semi"),
            Some("last_no_semi")
        );
        assert_eq!(
            extract_sapisid("SID=abc; __Secure-3PAPISID=sec456/uvw; HSID=def"),
            Some("sec456/uvw")
        );
        assert_eq!(extract_sapisid("SID=abc; SAPISID=; HSID=def"), None);
        assert_eq!(extract_sapisid("SID=abc; HSID=def"), None);
    }

    #[test]
    fn parse_headers_str_propagates_authuser_and_defaults_ua() {
        let raw = "Cookie: SID=1; SAPISID=abc\r\nX-Goog-AuthUser: 1\r\nUnknown-Header: ignored\r\n";
        let headers = parse_headers_str(raw).unwrap();
        assert_eq!(headers.get(COOKIE).unwrap(), "SID=1; SAPISID=abc");
        assert_eq!(headers.get("x-goog-authuser").unwrap(), "1");
        assert_eq!(headers.get(USER_AGENT).unwrap(), YT_USER_AGENT);
    }

    #[test]
    fn parse_headers_str_rejects_missing_cookie_or_invalid_header() {
        assert!(matches!(
            parse_headers_str("User-Agent: Test"),
            Err(YoutubeMusicError::InvalidHeaders)
        ));
        assert!(matches!(
            parse_headers_str("Cookie: bad\x07value"),
            Err(YoutubeMusicError::InvalidHeaders)
        ));
    }

    #[test]
    fn read_account_id_near_reads_and_trims_temp_file() {
        let dir = std::env::temp_dir().join(format!("ytpapi2-acct-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let headers_path = dir.join("headers.txt");
        let acct_path = dir.join("account_id.txt");

        assert_eq!(read_account_id_near(&headers_path), None);

        std::fs::write(&acct_path, "  \r\n").unwrap();
        assert_eq!(read_account_id_near(&headers_path), None);

        std::fs::write(&acct_path, "1234567890\r\n").unwrap();
        assert_eq!(
            read_account_id_near(&headers_path).as_deref(),
            Some("1234567890")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn thumbnail_url_returns_hqdefault_for_video_id() {
        let video = YoutubeMusicVideoRef {
            title: "Song".to_string(),
            author: "Artist".to_string(),
            album: "Album".to_string(),
            video_id: "dQw4w9WgXcQ".to_string(),
            duration: "3:33".to_string(),
        };
        assert_eq!(
            video.thumbnail_url(),
            "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg"
        );
    }

    #[test]
    fn normalize_and_is_editable_playlist_id_rules() {
        assert_eq!(normalize_playlist_id("VLPLabc123"), "PLabc123");
        assert_eq!(normalize_playlist_id("PLabc123"), "PLabc123");
        assert_eq!(normalize_playlist_id("  VLPLxyz  "), "PLxyz");
        assert_eq!(normalize_playlist_id("VLLM"), "LM");
        assert_eq!(normalize_playlist_id("LM"), "LM");
        assert_eq!(normalize_playlist_id("VL"), "");
        assert_eq!(normalize_playlist_id(""), "");
        assert_eq!(normalize_playlist_id("VLVLPL123"), "VLPL123");

        assert!(is_editable_playlist_id("VLPL1234567890abcdef"));
        assert!(is_editable_playlist_id("PL1234567890abcdef"));
        assert!(is_editable_playlist_id("  VLPLmy_list-1  "));

        assert!(!is_editable_playlist_id("VLLM"));
        assert!(!is_editable_playlist_id("LM"));
        assert!(!is_editable_playlist_id("RDAMVMdQw4w9WgXcQ"));
        assert!(!is_editable_playlist_id("VLRDAMPL123"));
        assert!(!is_editable_playlist_id("FEmusic_liked_playlists"));
        assert!(!is_editable_playlist_id("FEmusic_home"));
        assert!(!is_editable_playlist_id("UCiMhD4jzUqG-IgPzUmmytRQ"));
        assert!(!is_editable_playlist_id("MPREb_123456789"));
        assert!(!is_editable_playlist_id("OLAK5uy_123456789"));
        assert!(!is_editable_playlist_id(""));
        assert!(!is_editable_playlist_id("   "));
        assert!(!is_editable_playlist_id("VL"));
        assert!(!is_editable_playlist_id("PL"));
        assert!(!is_editable_playlist_id("VLPL"));
    }

    #[test]
    fn extract_watch_playlist_parses_filters_seed_dedups_and_limits() {
        let sample = serde_json::json!({
            "contents": {
                "singleColumnMusicWatchNextResultsRenderer": {
                    "tabbedRenderer": {
                        "watchNextTabbedResultsRenderer": {
                            "tabs": [
                                {
                                    "tabRenderer": {
                                        "title": "Up next",
                                        "content": {
                                            "musicQueueRenderer": {
                                                "content": {
                                                    "playlistPanelRenderer": {
                                                        "contents": [
                                                            {
                                                                "playlistPanelVideoRenderer": {
                                                                    "title": { "runs": [{ "text": "Seed Song" }] },
                                                                    "shortBylineText": { "runs": [{ "text": "Seed Artist" }] },
                                                                    "lengthText": { "runs": [{ "text": "4:00" }] },
                                                                    "videoId": "seed_vid"
                                                                }
                                                            },
                                                            {
                                                                "playlistPanelVideoRenderer": {
                                                                    "title": { "runs": [{ "text": "Blinding Lights" }] },
                                                                    "longBylineText": {
                                                                        "runs": [
                                                                            { "text": "The Weeknd" },
                                                                            { "text": " • " },
                                                                            {
                                                                                "text": "After Hours",
                                                                                "navigationEndpoint": {
                                                                                    "browseEndpoint": {
                                                                                        "browseId": "MPREb_after_hours",
                                                                                        "browseEndpointContextSupportedConfigs": {
                                                                                            "browseEndpointContextMusicConfig": {
                                                                                                "pageType": "MUSIC_PAGE_TYPE_ALBUM"
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                            },
                                                                            { "text": " • " },
                                                                            { "text": "2020" }
                                                                        ]
                                                                    },
                                                                    "shortBylineText": { "runs": [{ "text": "The Weeknd" }] },
                                                                    "lengthText": { "runs": [{ "text": "3:20" }] },
                                                                    "videoId": "vid_1"
                                                                }
                                                            },
                                                            {
                                                                "playlistPanelVideoWrapperRenderer": {
                                                                    "primaryRenderer": {
                                                                        "playlistPanelVideoRenderer": {
                                                                            "title": { "runs": [{ "text": "Blank Space" }] },
                                                                            "longBylineText": {
                                                                                "runs": [
                                                                                    { "text": "Taylor Swift" },
                                                                                    { "text": " • " },
                                                                                    {
                                                                                        "text": "1989",
                                                                                        "navigationEndpoint": {
                                                                                            "browseEndpoint": {
                                                                                                "browseId": "MPREb_1989"
                                                                                            }
                                                                                        }
                                                                                    },
                                                                                    { "text": " • " },
                                                                                    { "text": "2014" }
                                                                                ]
                                                                            },
                                                                            "lengthText": { "simpleText": "3:51" },
                                                                            "videoId": "vid_2"
                                                                        }
                                                                    },
                                                                    "counterpart": [
                                                                        {
                                                                            "counterpartRenderer": {
                                                                                "playlistPanelVideoRenderer": {
                                                                                    "title": { "runs": [{ "text": "Blank Space (Video)" }] },
                                                                                    "shortBylineText": { "runs": [{ "text": "Taylor Swift" }] },
                                                                                    "videoId": "vid_2_counterpart"
                                                                                }
                                                                            }
                                                                        }
                                                                    ]
                                                                }
                                                            },
                                                            {
                                                                "playlistPanelVideoRenderer": {
                                                                    "title": { "runs": [{ "text": "Blinding Lights (Duplicate)" }] },
                                                                    "shortBylineText": { "runs": [{ "text": "The Weeknd" }] },
                                                                    "lengthText": { "runs": [{ "text": "3:22" }] },
                                                                    "videoId": "vid_1"
                                                                }
                                                            },
                                                            {
                                                                "playlistPanelVideoRenderer": {
                                                                    "title": { "runs": [{ "text": "Tiny Desk Concert" }] },
                                                                    "longBylineText": {
                                                                        "runs": [
                                                                            { "text": "NPR Music" },
                                                                            { "text": " • " },
                                                                            { "text": "15M views" },
                                                                            { "text": " • " },
                                                                            { "text": "420K likes" }
                                                                        ]
                                                                    },
                                                                    "videoId": "vid_3"
                                                                }
                                                            },
                                                            {
                                                                "playlistPanelVideoRenderer": {
                                                                    "title": { "runs": [{ "text": "Get Lucky" }] },
                                                                    "longBylineText": {
                                                                        "runs": [
                                                                            { "text": "Daft Punk" },
                                                                            { "text": " & " },
                                                                            { "text": "Pharrell Williams" },
                                                                            { "text": " • " },
                                                                            { "text": "Random Access Memories" },
                                                                            { "text": " • " },
                                                                            { "text": "2013" }
                                                                        ]
                                                                    },
                                                                    "lengthText": { "runs": [{ "text": "6:09" }] },
                                                                    "videoId": "vid_4"
                                                                }
                                                            },
                                                            {
                                                                "playlistPanelVideoRenderer": {
                                                                    "title": { "runs": [{ "text": "Missing Video ID" }] }
                                                                }
                                                            }
                                                        ]
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            ]
                        }
                    }
                }
            }
        });

        let all = extract_watch_playlist(&sample, "seed_vid", 20);
        assert_eq!(all.len(), 4);

        assert_eq!(
            all[0],
            YoutubeMusicVideoRef {
                title: "Blinding Lights".to_string(),
                author: "The Weeknd".to_string(),
                album: "After Hours".to_string(),
                video_id: "vid_1".to_string(),
                duration: "3:20".to_string(),
            }
        );
        assert_eq!(
            all[1],
            YoutubeMusicVideoRef {
                title: "Blank Space".to_string(),
                author: "Taylor Swift".to_string(),
                album: "1989".to_string(),
                video_id: "vid_2".to_string(),
                duration: "3:51".to_string(),
            }
        );
        assert_eq!(
            all[2],
            YoutubeMusicVideoRef {
                title: "Tiny Desk Concert".to_string(),
                author: "NPR Music".to_string(),
                album: "".to_string(),
                video_id: "vid_3".to_string(),
                duration: "".to_string(),
            }
        );
        assert_eq!(
            all[3],
            YoutubeMusicVideoRef {
                title: "Get Lucky".to_string(),
                author: "Daft Punk & Pharrell Williams".to_string(),
                album: "Random Access Memories".to_string(),
                video_id: "vid_4".to_string(),
                duration: "6:09".to_string(),
            }
        );

        let limited = extract_watch_playlist(&sample, "seed_vid", 2);
        assert_eq!(limited.len(), 2);
        assert_eq!(limited[0].video_id, "vid_1");
        assert_eq!(limited[1].video_id, "vid_2");

        assert!(extract_watch_playlist(&sample, "seed_vid", 0).is_empty());
    }

    #[test]
    fn extract_lyrics_browse_id_finds_mplyt_and_handles_missing_or_unselectable() {
        let with_lyrics = serde_json::json!({
            "contents": {
                "singleColumnMusicWatchNextResultsRenderer": {
                    "tabbedRenderer": {
                        "watchNextTabbedResultsRenderer": {
                            "tabs": [
                                { "tabRenderer": { "title": "Up next" } },
                                {
                                    "tabRenderer": {
                                        "title": "Lyrics",
                                        "endpoint": {
                                            "browseEndpoint": {
                                                "browseId": "MPLYt_abc123xyz"
                                            }
                                        }
                                    }
                                },
                                {
                                    "tabRenderer": {
                                        "title": "Related",
                                        "endpoint": {
                                            "browseEndpoint": {
                                                "browseId": "MPTRt_related999"
                                            }
                                        }
                                    }
                                }
                            ]
                        }
                    }
                }
            }
        });
        assert_eq!(
            extract_lyrics_browse_id(&with_lyrics).as_deref(),
            Some("MPLYt_abc123xyz")
        );

        let without_lyrics = serde_json::json!({
            "tabs": [
                { "tabRenderer": { "title": "Up next" } },
                { "tabRenderer": { "title": "Lyrics", "unselectable": true } },
                {
                    "tabRenderer": {
                        "title": "Related",
                        "endpoint": { "browseEndpoint": { "browseId": "MPTRt_related999" } }
                    }
                }
            ]
        });
        assert_eq!(extract_lyrics_browse_id(&without_lyrics), None);

        let unselectable_with_endpoint = serde_json::json!({
            "tabs": [
                {
                    "tabRenderer": {
                        "title": "Lyrics",
                        "unselectable": true,
                        "endpoint": { "browseEndpoint": { "browseId": "MPLYt_disabled" } }
                    }
                }
            ]
        });
        assert_eq!(extract_lyrics_browse_id(&unselectable_with_endpoint), None);
    }

    #[test]
    fn extract_lyrics_parses_shelf_with_and_without_footer_and_empty() {
        let with_source = serde_json::json!({
            "contents": {
                "sectionListRenderer": {
                    "contents": [
                        {
                            "musicDescriptionShelfRenderer": {
                                "description": {
                                    "runs": [
                                        { "text": "Line 1\nLine 2\n" },
                                        { "text": "\nLine 3" }
                                    ]
                                },
                                "footer": {
                                    "runs": [
                                        { "text": "Source: LyricFind" }
                                    ]
                                }
                            }
                        }
                    ]
                }
            }
        });
        assert_eq!(
            extract_lyrics(&with_source),
            Some(Lyrics {
                text: "Line 1\nLine 2\n\nLine 3".to_string(),
                source: Some("Source: LyricFind".to_string()),
            })
        );

        let without_source = serde_json::json!({
            "musicDescriptionShelfRenderer": {
                "description": { "simpleText": "Instrumental chorus\nSecond line" }
            }
        });
        assert_eq!(
            extract_lyrics(&without_source),
            Some(Lyrics {
                text: "Instrumental chorus\nSecond line".to_string(),
                source: None,
            })
        );

        let empty_description = serde_json::json!({
            "musicDescriptionShelfRenderer": {
                "description": { "runs": [{ "text": "   \n\t  " }] },
                "footer": { "runs": [{ "text": "Source: LyricFind" }] }
            }
        });
        assert_eq!(extract_lyrics(&empty_description), None);

        let no_shelf = serde_json::json!({
            "contents": {
                "messageRenderer": {
                    "text": { "runs": [{ "text": "Lyrics not available" }] }
                }
            }
        });
        assert_eq!(extract_lyrics(&no_shelf), None);
    }

    #[test]
    fn rate_song_routes_and_payload_with_account_id_and_special_chars() {
        assert_eq!(LikeStatus::Like.route(), "like/like");
        assert_eq!(LikeStatus::Dislike.route(), "like/dislike");
        assert_eq!(LikeStatus::Indifferent.route(), "like/removelike");

        let plain = build_rate_song_body("1.20260101.01.00", None, "dQw4w9WgXcQ");
        assert_eq!(plain["context"]["client"]["clientName"], "WEB_REMIX");
        assert_eq!(
            plain["context"]["client"]["clientVersion"],
            "1.20260101.01.00"
        );
        assert!(plain["context"].get("user").is_none());
        assert_eq!(plain["target"]["videoId"], "dQw4w9WgXcQ");

        let special_video = "vid\"with\\quotes\nand_ユニコード";
        let special_acct = "acct\"123\\brand";
        let special_ver = "1.2026\"ver\\1";
        let body = build_rate_song_body(special_ver, Some(special_acct), special_video);
        let serialized = body.to_string();
        let reparsed: Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(reparsed["context"]["client"]["clientName"], "WEB_REMIX");
        assert_eq!(reparsed["context"]["client"]["clientVersion"], special_ver);
        assert_eq!(reparsed["context"]["user"]["onBehalfOfUser"], special_acct);
        assert_eq!(reparsed["target"]["videoId"], special_video);

        let empty_acct = build_rate_song_body("1.0", Some(""), "abc");
        assert!(empty_acct["context"].get("user").is_none());
    }

    #[test]
    fn add_to_playlist_payload_normalizes_id_handles_account_id_and_special_chars() {
        let body = build_add_to_playlist_body("1.2026.01", None, "VLPLabc_123", "vid_999");
        assert_eq!(body["context"]["client"]["clientName"], "WEB_REMIX");
        assert_eq!(body["context"]["client"]["clientVersion"], "1.2026.01");
        assert!(body["context"].get("user").is_none());
        assert_eq!(body["playlistId"], "PLabc_123");
        assert_eq!(
            body["actions"],
            serde_json::json!([
                {
                    "action": "ACTION_ADD_VIDEO",
                    "addedVideoId": "vid_999"
                }
            ])
        );

        let special_pl = "VLPLspecial\"id\\with\nnewline";
        let special_vid = "vid\"\\emoji🎵";
        let special_acct = "brand\"acct\\42";
        let body_with_acct =
            build_add_to_playlist_body("1.2026.01", Some(special_acct), special_pl, special_vid);
        let reparsed: Value = serde_json::from_str(&body_with_acct.to_string()).unwrap();
        assert_eq!(reparsed["playlistId"], "PLspecial\"id\\with\nnewline");
        assert_eq!(reparsed["context"]["user"]["onBehalfOfUser"], special_acct);
        assert_eq!(reparsed["actions"][0]["action"], "ACTION_ADD_VIDEO");
        assert_eq!(reparsed["actions"][0]["addedVideoId"], special_vid);
    }

    #[test]
    fn watch_playlist_payload_sets_rdamvm_and_audio_flags() {
        let body = build_watch_playlist_body("1.2026.01", Some("brand_1"), "abc123");
        assert_eq!(body["context"]["client"]["clientName"], "WEB_REMIX");
        assert_eq!(body["context"]["user"]["onBehalfOfUser"], "brand_1");
        assert_eq!(body["videoId"], "abc123");
        assert_eq!(body["playlistId"], "RDAMVMabc123");
        assert_eq!(body["isAudioOnly"], true);
        assert_eq!(body["enablePersistentPlaylistPanel"], true);
    }

    #[test]
    fn parse_innertube_response_validates_http_and_json_errors() {
        let ok = parse_innertube_response("like/like", reqwest::StatusCode::OK, r#"{"ok":true}"#)
            .unwrap();
        assert_eq!(ok["ok"], true);

        let empty_ok =
            parse_innertube_response("like/removelike", reqwest::StatusCode::NO_CONTENT, "")
                .unwrap();
        assert!(empty_ok.is_null());

        let json_err = parse_innertube_response(
            "like/like",
            reqwest::StatusCode::OK,
            r#"{"error":{"code":400,"message":"Invalid argument"}}"#,
        );
        assert!(matches!(
            json_err,
            Err(YoutubeMusicError::YoutubeMusicError(_))
        ));

        let http_json_err = parse_innertube_response(
            "like/like",
            reqwest::StatusCode::UNAUTHORIZED,
            r#"{"error":{"code":401,"message":"Unauthenticated"}}"#,
        );
        assert!(matches!(
            http_json_err,
            Err(YoutubeMusicError::YoutubeMusicError(_))
        ));

        let http_plain_err = parse_innertube_response(
            "browse/edit_playlist",
            reqwest::StatusCode::INTERNAL_SERVER_ERROR,
            "Internal Server Error",
        );
        assert!(matches!(http_plain_err, Err(YoutubeMusicError::Other(_))));
    }
}
