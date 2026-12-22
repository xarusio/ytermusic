use std::{collections::HashSet, fmt::Display};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::YoutubeMusicPlaylistRef;

/// Applies recursively the `transformer` function to the given json value
/// and returns the transformed values.
pub(crate) fn from_json<T: PartialEq>(
    json: &Value,
    transformer: impl Fn(&Value) -> Option<T>,
) -> crate::Result<Vec<T>> {
    /// Execute a function on each element of a json value recursively.
    /// When the function returns something, the value is added to the result.
    pub(crate) fn inner_crawl<T: PartialEq>(
        value: &Value,
        playlists: &mut Vec<T>,
        transformer: &impl Fn(&Value) -> Option<T>,
    ) {
        if let Some(e) = transformer(value) {
            // Maybe an hashset would be better
            if !playlists.contains(&e) {
                playlists.push(e);
            }
            return;
        }
        match value {
            Value::Array(a) => a
                .iter()
                .for_each(|x| inner_crawl(x, playlists, transformer)),
            Value::Object(a) => a
                .values()
                .for_each(|x| inner_crawl(x, playlists, transformer)),
            _ => (),
        }
    }
    let mut playlists = Vec::new();
    inner_crawl(json, &mut playlists, &transformer);
    Ok(playlists)
}

#[derive(Debug, Clone, PartialOrd, Eq, Ord, PartialEq, Hash, Serialize, Deserialize)]
pub struct YoutubeMusicVideoRef {
    pub title: String,
    pub author: String,
    pub album: String,
    pub video_id: String,
    pub duration: String,
}

impl YoutubeMusicVideoRef {
    pub fn thumbnail_url(&self) -> String {
        format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", self.video_id)
    }
}

impl Display for YoutubeMusicVideoRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} | {}", self.author, self.title)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lyrics {
    pub text: String,
    pub source: Option<String>,
}

/// Tries to extract a playlist from a json value.
/// Quite flexible to reduce odds of API change breaking this.
pub(crate) fn get_playlist(value: &Value) -> Option<YoutubeMusicPlaylistRef> {
    let object = value.as_object()?;
    let title_text = get_text(object.get("title")?, true, false)?;
    let subtitle = object
        .get("subtitle")
        .and_then(|x| get_text(x, false, false));
    let browse_id = &object
        .get("navigationEndpoint")
        .and_then(|x| x.get("browseEndpoint"))
        .and_then(|x| x.get("browseId"))
        .and_then(Value::as_str)?;
    Some(YoutubeMusicPlaylistRef {
        name: title_text,
        subtitle: subtitle.unwrap_or_default(),
        browse_id: browse_id.to_string(),
    })
}

#[derive(Debug, Clone, PartialOrd, Eq, Ord, PartialEq, Hash, Serialize, Deserialize)]
pub struct Continuation {
    pub(crate) continuation: String,
    pub(crate) click_tracking_params: String,
}

pub fn get_continuation(value: &Value) -> Option<Continuation> {
    let continuation = value
        .get("nextContinuationData")
        .and_then(|x| x.get("continuation"))
        .and_then(Value::as_str)?;
    let click_tracking_params = value
        .get("nextContinuationData")
        .and_then(|x| x.get("clickTrackingParams"))
        .and_then(Value::as_str)?;
    Some(Continuation {
        continuation: continuation.to_string(),
        click_tracking_params: click_tracking_params.to_string(),
    })
}

pub fn get_playlist_search(value: &Value) -> Option<YoutubeMusicPlaylistRef> {
    let browse_id = &value
        .get("navigationEndpoint")
        .and_then(|x| x.get("browseEndpoint"))
        .and_then(|x| x.get("browseId"))
        .and_then(Value::as_str)?;
    let titles: Vec<String> = value
        .get("flexColumns")?
        .as_array()?
        .iter()
        .flat_map(|x| {
            x.get("musicResponsiveListItemFlexColumnRenderer")
                .and_then(|x| x.get("text"))
                .and_then(|x| get_text(x, false, false))
        })
        .collect();
    Some(YoutubeMusicPlaylistRef {
        name: titles.first()?.clone(),
        subtitle: titles.get(1)?.clone(),
        browse_id: browse_id.to_string(),
    })
}

pub fn extract_playlist_info(value: &Value) -> Option<(String, String)> {
    let header = value.get("header")?.get("musicDetailHeaderRenderer")?;
    let title = get_text(header.get("title")?, false, false)?;
    let subtitles = header
        .get("subtitle")?
        .get("runs")?
        .as_array()?
        .iter()
        .flat_map(|x| get_text(x, false, false))
        .filter(|x| x != " • ")
        .collect::<Vec<String>>();
    Some((title, subtitles.get(1)?.clone()))
}

pub fn get_video_from_album(value: &Value) -> Option<YoutubeMusicVideoRef> {
    let video_id = value
        .get("playlistItemData")
        .and_then(|x| x.get("videoId"))
        .and_then(Value::as_str)?;
    let title: Vec<String> = value
        .get("flexColumns")?
        .as_array()?
        .iter()
        .flat_map(|x| {
            x.get("musicResponsiveListItemFlexColumnRenderer")
                .and_then(|x| x.get("text"))
                .and_then(|x| get_text(x, false, false))
        })
        .collect();
    Some(YoutubeMusicVideoRef {
        title: title.first()?.clone(),
        author: String::new(),
        album: String::new(),
        video_id: video_id.to_string(),
        duration: String::new(),
    })
}

/// Tries to extract the text from a json value.
/// text_clean: Weather to include singleton text.
/// dot: Weather to use the dotted text instead of the space
fn get_text(value: &Value, text_clean: bool, dot: bool) -> Option<String> {
    if let Some(e) = value.as_str() {
        Some(e.to_string())
    } else {
        let obj = value.as_object()?;
        if let Some(e) = obj.get("text") {
            if text_clean && obj.values().count() == 1 {
                return None;
            }
            get_text(e, text_clean, dot)
        } else if let Some(e) = obj.get("runs") {
            let k = e
                .as_array()?
                .iter()
                .flat_map(|x| get_text(x, text_clean, dot))
                .collect::<Vec<_>>();
            if k.is_empty() {
                None
            } else {
                Some(join_clean(&k, dot))
            }
        } else {
            None
        }
    }
}

fn join_clean(strings: &[String], dot: bool) -> String {
    strings
        .iter()
        .map(|x| x.trim())
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(if dot { " • " } else { " " })
}

/// Tries to find a video id in the json
pub fn get_videoid(value: &Value) -> Option<String> {
    match value {
        Value::Array(e) => e.iter().find_map(get_videoid),
        Value::Object(e) => e
            .get("videoId")
            .and_then(Value::as_str)
            .map(|x| x.to_string())
            .or_else(|| e.values().find_map(get_videoid)),
        _ => None,
    }
}

/// Tries to extract a video from a json value.
/// Quite flexible to reduce odds of API change breaking this.
pub(crate) fn get_video(value: &Value) -> Option<YoutubeMusicVideoRef> {
    // Extract the text part (title, author, album) from a json value.
    let mut texts = value
        .as_object()?
        .get("flexColumns")?
        .as_array()?
        .iter()
        .flat_map(|x| {
            x.as_object()
                .and_then(|x| x.values().next())
                .and_then(|x| get_text(x, true, true))
        });

    Some(YoutubeMusicVideoRef {
        video_id: get_videoid(value)?,
        title: texts.next()?,
        author: texts.next()?,
        album: texts.next().unwrap_or_default(),
        duration: String::new(),
    })
}

fn extract_runs_text(value: &Value) -> Option<String> {
    if let Some(s) = value.as_str() {
        return Some(s.to_string());
    }
    let obj = value.as_object()?;
    if let Some(s) = obj.get("simpleText").and_then(Value::as_str) {
        return Some(s.to_string());
    }
    if let Some(runs) = obj.get("runs").and_then(Value::as_array) {
        let mut out = String::new();
        for run in runs {
            if let Some(t) = run.get("text").and_then(Value::as_str) {
                out.push_str(t);
            }
        }
        if !out.is_empty() {
            return Some(out);
        }
    }
    if let Some(s) = obj.get("text").and_then(Value::as_str) {
        return Some(s.to_string());
    }
    None
}

fn is_separator_token(s: &str) -> bool {
    let trimmed = s.trim();
    trimmed == "•" || trimmed == "·"
}

fn is_year_or_stat(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.len() == 4 && trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.ends_with(" views")
        || lower.ends_with(" view")
        || lower.ends_with(" plays")
        || lower.ends_with(" play")
        || lower.ends_with(" likes")
        || lower.ends_with(" like")
}

fn extract_album_from_runs(value: &Value) -> Option<String> {
    let runs = value.get("runs")?.as_array()?;
    for run in runs {
        let browse = run
            .get("navigationEndpoint")
            .and_then(|n| n.get("browseEndpoint"));
        let Some(browse) = browse else {
            continue;
        };
        let is_album_page = browse
            .get("browseEndpointContextSupportedConfigs")
            .and_then(|c| c.get("browseEndpointContextMusicConfig"))
            .and_then(|c| c.get("pageType"))
            .and_then(Value::as_str)
            == Some("MUSIC_PAGE_TYPE_ALBUM");
        let is_album_id = browse
            .get("browseId")
            .and_then(Value::as_str)
            .is_some_and(|id| id.starts_with("MPREb_"));
        if is_album_page || is_album_id {
            if let Some(text) = run
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                return Some(text.to_string());
            }
        }
    }
    None
}

fn split_byline_segments(value: &Value) -> Vec<String> {
    let mut segments = Vec::new();
    let push_split = |text: &str, out: &mut Vec<String>| {
        for part in text.split(" • ").flat_map(|s| s.split(" · ")) {
            let trimmed = part.trim();
            if !trimmed.is_empty() && !is_separator_token(trimmed) {
                out.push(trimmed.to_string());
            }
        }
    };

    if let Some(runs) = value.get("runs").and_then(Value::as_array) {
        let mut current = String::new();
        for run in runs {
            let Some(text) = run.get("text").and_then(Value::as_str) else {
                continue;
            };
            if is_separator_token(text) {
                if !current.trim().is_empty() {
                    push_split(&current, &mut segments);
                }
                current.clear();
            } else {
                current.push_str(text);
            }
        }
        if !current.trim().is_empty() {
            push_split(&current, &mut segments);
        }
    } else if let Some(text) = extract_runs_text(value) {
        push_split(&text, &mut segments);
    }

    segments
}

fn parse_playlist_panel_video(renderer: &Value) -> Option<YoutubeMusicVideoRef> {
    let obj = renderer.as_object()?;
    let video_id = obj
        .get("videoId")
        .and_then(Value::as_str)
        .or_else(|| {
            obj.get("navigationEndpoint")
                .and_then(|n| n.get("watchEndpoint"))
                .and_then(|w| w.get("videoId"))
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())?;

    let title = obj
        .get("title")
        .and_then(extract_runs_text)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;

    let long_byline = obj.get("longBylineText");
    let short_byline = obj.get("shortBylineText");

    let long_segments = long_byline.map(split_byline_segments).unwrap_or_default();
    let short_segments = short_byline.map(split_byline_segments).unwrap_or_default();

    let author = short_segments
        .first()
        .or_else(|| long_segments.first())
        .cloned()
        .unwrap_or_default();

    let album = long_byline
        .and_then(extract_album_from_runs)
        .or_else(|| {
            long_segments
                .get(1)
                .filter(|seg| !is_year_or_stat(seg))
                .cloned()
        })
        .or_else(|| {
            short_segments
                .get(1)
                .filter(|seg| !is_year_or_stat(seg))
                .cloned()
        })
        .unwrap_or_default();

    let duration = obj
        .get("lengthText")
        .and_then(extract_runs_text)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    Some(YoutubeMusicVideoRef {
        title,
        author,
        album,
        video_id: video_id.to_string(),
        duration,
    })
}

fn collect_playlist_panel_videos(value: &Value, out: &mut Vec<YoutubeMusicVideoRef>) {
    match value {
        Value::Array(arr) => {
            for item in arr {
                collect_playlist_panel_videos(item, out);
            }
        }
        Value::Object(map) => {
            if let Some(wrapper) = map.get("playlistPanelVideoWrapperRenderer") {
                if let Some(primary) = wrapper
                    .get("primaryRenderer")
                    .and_then(|p| p.get("playlistPanelVideoRenderer"))
                {
                    if let Some(video) = parse_playlist_panel_video(primary) {
                        out.push(video);
                    }
                }
                return;
            }
            if let Some(renderer) = map.get("playlistPanelVideoRenderer") {
                if let Some(video) = parse_playlist_panel_video(renderer) {
                    out.push(video);
                }
                return;
            }
            for child in map.values() {
                collect_playlist_panel_videos(child, out);
            }
        }
        _ => {}
    }
}

/// Extracts `playlistPanelVideoRenderer` entries from a `youtubei/v1/next` response,
/// skipping the seed `video_id`, deduplicating by `video_id`, and capping at `limit`.
pub(crate) fn extract_watch_playlist(
    json: &Value,
    seed_video_id: &str,
    limit: usize,
) -> Vec<YoutubeMusicVideoRef> {
    if limit == 0 {
        return Vec::new();
    }
    let mut raw = Vec::new();
    collect_playlist_panel_videos(json, &mut raw);

    let mut seen = HashSet::new();
    let mut results = Vec::new();
    for video in raw {
        if video.video_id.is_empty() || video.video_id == seed_video_id {
            continue;
        }
        if seen.insert(video.video_id.clone()) {
            results.push(video);
            if results.len() >= limit {
                break;
            }
        }
    }
    results
}

/// Finds the lyrics tab's `MPLYt...` browseId from a `youtubei/v1/next` response.
pub(crate) fn extract_lyrics_browse_id(value: &Value) -> Option<String> {
    match value {
        Value::Array(arr) => arr.iter().find_map(extract_lyrics_browse_id),
        Value::Object(map) => {
            if let Some(tab) = map.get("tabRenderer") {
                let unselectable = tab
                    .get("unselectable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !unselectable {
                    if let Some(browse_id) = tab
                        .get("endpoint")
                        .and_then(|e| e.get("browseEndpoint"))
                        .and_then(|b| b.get("browseId"))
                        .and_then(Value::as_str)
                    {
                        if browse_id.starts_with("MPLYt") {
                            return Some(browse_id.to_string());
                        }
                    }
                }
            }
            map.values().find_map(extract_lyrics_browse_id)
        }
        _ => None,
    }
}

/// Extracts lyrics text and optional source footer from a `musicDescriptionShelfRenderer`
/// inside a `youtubei/v1/browse` response.
pub(crate) fn extract_lyrics(value: &Value) -> Option<Lyrics> {
    match value {
        Value::Array(arr) => arr.iter().find_map(extract_lyrics),
        Value::Object(map) => {
            if let Some(shelf) = map.get("musicDescriptionShelfRenderer") {
                if let Some(text) = shelf
                    .get("description")
                    .and_then(extract_runs_text)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    let source = shelf
                        .get("footer")
                        .and_then(extract_runs_text)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    return Some(Lyrics { text, source });
                }
            }
            map.values().find_map(extract_lyrics)
        }
        _ => None,
    }
}
