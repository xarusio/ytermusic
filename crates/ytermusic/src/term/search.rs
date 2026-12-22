use std::collections::HashSet;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, RwLock,
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use flume::Sender;
use log::error;
use ratatui::{
    layout::{Alignment, Rect},
    style::Style,
    widgets::{Block, BorderType, Borders, Paragraph},
    Frame,
};
use tokio::task::{JoinHandle, JoinSet};
use ytpapi2::{SearchResults, YoutubeMusicPlaylistRef, YoutubeMusicVideoRef};

use crate::{
    consts::CONFIG,
    run_service,
    structures::sound_action::SoundAction,
    tasks::api::{current_api, FETCH_LIMIT},
    utils::{invert, to_bidi_string},
    DATABASE,
};

use super::{
    item_list::{ListItem, ListItemAction},
    playlist::format_playlist,
    screen_area, split_y_start, EventResponse, ManagerMessage, Screen, Screens,
};

struct SearchResetGuard {
    searching: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    my_gen: u64,
}

impl Drop for SearchResetGuard {
    fn drop(&mut self) {
        if self.generation.load(Ordering::SeqCst) == self.my_gen {
            self.searching.store(false, Ordering::SeqCst);
        }
    }
}

pub struct Search {
    pub text: String,
    cursor: usize,
    pub goto: Screens,
    pub list: Arc<RwLock<ListItem<Status>>>,
    pub search_handle: Option<JoinHandle<()>>,
    pub action_sender: Sender<SoundAction>,
    searching: Arc<AtomicBool>,
    search_generation: Arc<AtomicU64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Local(YoutubeMusicVideoRef),
    Unknown(YoutubeMusicVideoRef),
    PlayList(YoutubeMusicPlaylistRef, Vec<YoutubeMusicVideoRef>),
}

impl ListItemAction for Status {
    fn render_style(&self, _: &str, selected: bool) -> Style {
        let theme = CONFIG.player.resolved_styles();
        let k = match self {
            Self::Local(_) => theme.text_next,
            Self::Unknown(_) => theme.text_downloading,
            Self::PlayList(_, _) => theme.text_next,
        };
        if selected {
            invert(k)
        } else {
            k
        }
    }
}

fn local_badge() -> &'static str {
    if CONFIG.player.ascii_icons {
        "[C] "
    } else {
        "[cached] "
    }
}

fn online_badge() -> &'static str {
    if CONFIG.player.ascii_icons {
        "[O] "
    } else {
        "[online] "
    }
}

fn playlist_badge() -> &'static str {
    if CONFIG.player.ascii_icons {
        "[P] "
    } else {
        "[playlist] "
    }
}

impl Screen for Search {
    fn on_mouse_press(
        &mut self,
        mouse_event: crossterm::event::MouseEvent,
        frame_data: &Rect,
    ) -> EventResponse {
        let area = screen_area(*frame_data);
        let splitted = split_y_start(area, 3);
        if let Some(e) = self
            .list
            .write()
            .unwrap()
            .on_mouse_press(mouse_event, &splitted[1])
        {
            self.execute_status(e, mouse_event.modifiers)
        } else {
            EventResponse::None
        }
    }

    fn on_key_press(&mut self, key: KeyEvent, _: &Rect) -> EventResponse {
        if KeyCode::Esc == key.code {
            return ManagerMessage::ChangeState(self.goto).event();
        }

        // Queue actions via Alt+a (append) and Alt+n (play next)
        if key.modifiers.contains(KeyModifiers::ALT) {
            match key.code {
                KeyCode::Char('a') | KeyCode::Char('A') => {
                    if let Some(selected) = self.list.read().unwrap().select().cloned() {
                        return self.queue_append_status(selected);
                    }
                    return EventResponse::None;
                }
                KeyCode::Char('n') | KeyCode::Char('N') => {
                    if let Some(selected) = self.list.read().unwrap().select().cloned() {
                        return self.queue_next_status(selected);
                    }
                    return EventResponse::None;
                }
                _ => {}
            }
        }

        if let Some(e) = self.list.write().unwrap().on_search_nav_key(key).cloned() {
            return self.execute_status(e, key.modifiers);
        }

        let textbefore = self.text.trim().to_owned();
        self.apply_text_edit(key);

        let trimmed = self.text.trim().to_owned();
        if textbefore == trimmed {
            return EventResponse::None;
        }

        if let Some(handle) = self.search_handle.take() {
            handle.abort();
        }
        let gen_id = self.search_generation.fetch_add(1, Ordering::SeqCst) + 1;

        if trimmed.is_empty() {
            self.searching.store(false, Ordering::SeqCst);
            let mut list = self.list.write().unwrap();
            list.set_empty_message("Type to search cached and YouTube Music tracks".to_string());
            list.update_contents(Vec::new());
            return EventResponse::None;
        }

        let text = trimmed.to_lowercase();
        let cached_prefix = local_badge();
        let mut seen_ids = HashSet::new();

        let local = DATABASE
            .read()
            .iter()
            .filter(|x| {
                x.title.to_lowercase().contains(&text) || x.author.to_lowercase().contains(&text)
            })
            .take(100)
            .cloned()
            .map(|video| {
                seen_ids.insert(video.video_id.clone());
                (
                    format!("{cached_prefix}{}", to_bidi_string(&video.to_string())),
                    Status::Local(video),
                )
            })
            .collect::<Vec<_>>();

        let api = current_api();

        {
            let mut list = self.list.write().unwrap();
            if api.is_some() {
                list.set_empty_message("Searching...".to_string());
            } else {
                list.set_empty_message("No cached tracks matched (offline)".to_string());
            }
            list.update_contents(local.clone());
        }

        if let Some(api) = api {
            let query = trimmed;
            let items = self.list.clone();
            let searching = self.searching.clone();
            let generation = self.search_generation.clone();
            searching.store(true, Ordering::SeqCst);

            self.search_handle = Some(run_service(async move {
                let _guard = SearchResetGuard {
                    searching,
                    generation,
                    my_gen: gen_id,
                };
                // Sleep to prevent spamming the api
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                let mut item = Vec::new();
                let mut playlists = Vec::new();
                let cached_prefix = local_badge();
                let online_prefix = online_badge();
                let pl_prefix = playlist_badge();

                match api
                    .search(&query.replace('\\', "\\\\").replace('\"', "\\\""), 0)
                    .await
                {
                    Ok(SearchResults {
                        videos: e,
                        playlists: p,
                    }) => {
                        for video in e.into_iter() {
                            if seen_ids.contains(&video.video_id) {
                                continue;
                            }
                            seen_ids.insert(video.video_id.clone());
                            let id = video.video_id.clone();
                            let is_local = DATABASE.read().iter().any(|x| x.video_id == id);
                            let prefix = if is_local {
                                cached_prefix
                            } else {
                                online_prefix
                            };
                            item.push((
                                format!("{prefix}{}", to_bidi_string(&video.to_string())),
                                if is_local {
                                    Status::Local(video)
                                } else {
                                    Status::Unknown(video)
                                },
                            ));
                        }
                        playlists = p;
                    }
                    Err(e) => {
                        error!("{e:?}");
                    }
                }
                let mut combined = local;
                combined.append(&mut item);
                {
                    let mut list = items.write().unwrap();
                    list.set_empty_message("No results found".to_string());
                    list.update_contents(combined);
                }

                // Owned by this task so they are aborted when the search text changes
                let mut fetches = JoinSet::new();
                for playlist in playlists {
                    let api = api.clone();
                    let items = items.clone();
                    fetches.spawn(async move {
                        let permit = FETCH_LIMIT.acquire().await.unwrap();
                        let videos = api.get_playlist(&playlist, 0).await;
                        drop(permit);
                        match videos {
                            Ok(e) => {
                                if e.is_empty() {
                                    return;
                                }
                                items.write().unwrap().add_element((
                                    format_playlist(
                                        &format!(
                                            "{pl_prefix}{} ({})",
                                            to_bidi_string(&playlist.name),
                                            to_bidi_string(&playlist.subtitle)
                                        ),
                                        &e,
                                    ),
                                    Status::PlayList(playlist, e),
                                ));
                            }
                            Err(e) => {
                                error!("{e:?}");
                            }
                        };
                    });
                }
                while fetches.join_next().await.is_some() {}
            }));
        } else {
            self.searching.store(false, Ordering::SeqCst);
        }

        EventResponse::None
    }

    fn render(&mut self, frame: &mut Frame) {
        let area = screen_area(frame.size());
        let splitted = split_y_start(area, 3);
        let theme = CONFIG.player.resolved_styles();

        let title = if current_api().is_none() {
            " Search (offline - local only) "
        } else if self.searching.load(Ordering::SeqCst) {
            " Search (searching...) "
        } else {
            " Search "
        };

        let inner_w = splitted[0].width.saturating_sub(2) as usize;
        let (visible_text, cursor_col) = self.visible_input_window(inner_w);

        frame.render_widget(
            Paragraph::new(visible_text)
                .style(theme.text_searching)
                .alignment(Alignment::Left)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_style(theme.text_next)
                        .title(title)
                        .border_type(BorderType::Plain),
                ),
            splitted[0],
        );

        if splitted[0].width >= 3 && splitted[0].height >= 3 {
            let cx = splitted[0]
                .x
                .saturating_add(1)
                .saturating_add(cursor_col as u16)
                .min(splitted[0].x + splitted[0].width.saturating_sub(2));
            let cy = splitted[0].y.saturating_add(1);
            frame.set_cursor(cx, cy);
        }

        let items = self.list.read().unwrap();
        frame.render_widget(&*items, splitted[1]);
    }

    fn handle_global_message(&mut self, _: super::ManagerMessage) -> EventResponse {
        EventResponse::None
    }

    fn close(&mut self, _: Screens) -> EventResponse {
        EventResponse::None
    }

    fn open(&mut self) -> EventResponse {
        EventResponse::None
    }

    fn is_text_input_active(&self) -> bool {
        true
    }

    fn footer_hints(&self) -> String {
        "[Enter] Play now  [Ctrl+Enter] Add to queue  [Alt+n] Play next  [Up/Down] Navigate  [Esc] Back"
            .to_string()
    }
}

impl Search {
    pub fn new(action_sender: Sender<SoundAction>) -> Self {
        let mut list = ListItem::new(" Select a song to play ".to_string());
        list.set_empty_message("Type to search cached and YouTube Music tracks".to_string());
        Self {
            text: String::new(),
            cursor: 0,
            list: Arc::new(RwLock::new(list)),
            goto: Screens::MusicPlayer,
            search_handle: None,
            action_sender,
            searching: Arc::new(AtomicBool::new(false)),
            search_generation: Arc::new(AtomicU64::new(0)),
        }
    }

    fn char_len(&self) -> usize {
        self.text.chars().count()
    }

    fn byte_index_of_char(&self, char_idx: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_idx)
            .map(|(i, _)| i)
            .unwrap_or(self.text.len())
    }

    fn apply_text_edit(&mut self, key: KeyEvent) {
        let len = self.char_len();
        self.cursor = self.cursor.min(len);
        match key.code {
            KeyCode::Left => {
                self.cursor = self.cursor.saturating_sub(1);
            }
            KeyCode::Right => {
                self.cursor = (self.cursor + 1).min(len);
            }
            KeyCode::Home => {
                self.cursor = 0;
            }
            KeyCode::End => {
                self.cursor = len;
            }
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    let start = self.byte_index_of_char(self.cursor - 1);
                    let end = self.byte_index_of_char(self.cursor);
                    self.text.replace_range(start..end, "");
                    self.cursor -= 1;
                }
            }
            KeyCode::Delete => {
                if self.cursor < len {
                    let start = self.byte_index_of_char(self.cursor);
                    let end = self.byte_index_of_char(self.cursor + 1);
                    self.text.replace_range(start..end, "");
                }
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.text.clear();
                self.cursor = 0;
            }
            KeyCode::Char('w') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if self.cursor > 0 {
                    let end_byte = self.byte_index_of_char(self.cursor);
                    let before: Vec<char> = self.text[..end_byte].chars().collect();
                    let mut new_cursor = before.len();
                    while new_cursor > 0 && before[new_cursor - 1].is_whitespace() {
                        new_cursor -= 1;
                    }
                    while new_cursor > 0 && !before[new_cursor - 1].is_whitespace() {
                        new_cursor -= 1;
                    }
                    let start_byte = self.byte_index_of_char(new_cursor);
                    self.text.replace_range(start_byte..end_byte, "");
                    self.cursor = new_cursor;
                }
            }
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                let byte_idx = self.byte_index_of_char(self.cursor);
                self.text.insert(byte_idx, c);
                self.cursor += 1;
            }
            _ => {}
        }
    }

    fn visible_input_window(&self, inner_width: usize) -> (String, usize) {
        if inner_width == 0 {
            return (String::new(), 0);
        }
        let chars: Vec<char> = self.text.chars().collect();
        let cursor = self.cursor.min(chars.len());
        let max_visible = inner_width.saturating_sub(1).max(1);
        let scroll = cursor.saturating_sub(max_visible);
        let slice: String = chars.iter().skip(scroll).take(inner_width).collect();
        (slice, cursor.saturating_sub(scroll))
    }

    fn queue_append_status(&self, e: Status) -> EventResponse {
        match e {
            Status::Local(video) | Status::Unknown(video) => {
                let _ = self.action_sender.send(SoundAction::AppendToQueue(video));
                EventResponse::None
            }
            Status::PlayList(playlist, videos) => {
                ManagerMessage::Inspect(playlist.name, Screens::Search, videos)
                    .pass_to(Screens::PlaylistViewer)
                    .event()
            }
        }
    }

    fn queue_next_status(&self, e: Status) -> EventResponse {
        match e {
            Status::Local(video) | Status::Unknown(video) => {
                let _ = self.action_sender.send(SoundAction::PlayNext(video));
                EventResponse::None
            }
            Status::PlayList(playlist, videos) => {
                ManagerMessage::Inspect(playlist.name, Screens::Search, videos)
                    .pass_to(Screens::PlaylistViewer)
                    .event()
            }
        }
    }

    pub fn execute_status(&self, e: Status, modifiers: KeyModifiers) -> EventResponse {
        match e {
            Status::Local(video) | Status::Unknown(video) => {
                if modifiers.contains(KeyModifiers::CONTROL) {
                    let _ = self.action_sender.send(SoundAction::AppendToQueue(video));
                    EventResponse::None
                } else {
                    let _ = self.action_sender.send(SoundAction::PlayNow(video));
                    ManagerMessage::PlayerFrom(Screens::Playlist).event()
                }
            }
            Status::PlayList(e, v) => ManagerMessage::Inspect(e.name, Screens::Search, v)
                .pass_to(Screens::PlaylistViewer)
                .event(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_typing_jk_plus_minus_g_is_not_hijacked() {
        let (tx, _rx) = flume::unbounded();
        let mut search = Search::new(tx);
        let rect = Rect::new(0, 0, 80, 24);

        for c in ['j', 'k', '+', '-', 'g', 'G'] {
            let mods = if c.is_uppercase() {
                KeyModifiers::SHIFT
            } else {
                KeyModifiers::NONE
            };
            search.on_key_press(KeyEvent::new(KeyCode::Char(c), mods), &rect);
        }
        assert_eq!(search.text, "jk+-gG");
        assert_eq!(search.cursor, 6);
        assert!(search.is_text_input_active());
    }

    #[test]
    fn search_cursor_editing_and_shortcuts() {
        let (tx, _rx) = flume::unbounded();
        let mut search = Search::new(tx);

        for c in "hello world".chars() {
            search.apply_text_edit(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert_eq!(search.text, "hello world");
        assert_eq!(search.cursor, 11);

        // Move left 5 and insert "café "
        for _ in 0..5 {
            search.apply_text_edit(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        }
        for c in "café ".chars() {
            search.apply_text_edit(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert_eq!(search.text, "hello café world");

        // Ctrl+W deletes previous word ("café ")
        search.apply_text_edit(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
        assert_eq!(search.text, "hello world");

        // Home + Delete removes 'h'
        search.apply_text_edit(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
        search.apply_text_edit(KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE));
        assert_eq!(search.text, "ello world");

        // End + Backspace removes 'd'
        search.apply_text_edit(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        search.apply_text_edit(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(search.text, "ello worl");

        // Ctrl+U clears the query
        search.apply_text_edit(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert_eq!(search.text, "");
        assert_eq!(search.cursor, 0);
    }
}
