use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use flume::Sender;
use ratatui::{layout::Rect, style::Style, widgets::Paragraph, Frame};
use ytpapi2::YoutubeMusicVideoRef;

use crate::{
    config::KeyAction,
    consts::CONFIG,
    structures::sound_action::SoundAction,
    utils::{invert, to_bidi_string, truncate_ellipsis},
    DATABASE,
};

use super::{
    item_list::{ListItem, ListItemAction},
    screen_area, split_y_start, EventResponse, ManagerMessage, Screen, Screens,
};

#[derive(Clone)]
pub struct PlayListAction(usize, bool);

impl ListItemAction for PlayListAction {
    fn render_style(&self, _: &str, selected: bool) -> Style {
        let theme = CONFIG.player.resolved_styles();
        let base = if self.1 {
            theme.text_downloading
        } else {
            theme.text_next
        };
        if selected {
            invert(base)
        } else {
            base
        }
    }
}

pub struct PlaylistView {
    pub items: ListItem<PlayListAction>,
    pub videos: Vec<YoutubeMusicVideoRef>,
    pub goto: Screens,
    pub sender: Sender<SoundAction>,
    playlist_name: String,
    filtering: bool,
    filter_text: String,
}

impl PlaylistView {
    #[allow(dead_code)]
    pub fn new(sender: Sender<SoundAction>) -> Self {
        let mut items = ListItem::new(" Playlist ".to_owned());
        items.set_empty_message("This playlist is empty".to_string());
        Self {
            items,
            videos: Vec::new(),
            goto: Screens::Playlist,
            sender,
            playlist_name: String::new(),
            filtering: false,
            filter_text: String::new(),
        }
    }

    fn show_filter_bar(&self) -> bool {
        self.filtering || !self.filter_text.is_empty()
    }

    fn play_from(&self, index: usize) -> EventResponse {
        let _ = self.sender.send(SoundAction::PlayPlaylistAt {
            name: self.playlist_name.clone(),
            videos: self.videos.clone(),
            start_index: index,
            seek_secs: None,
        });
        EventResponse::Message(vec![ManagerMessage::PlayerFrom(Screens::Playlist)])
    }

    fn handle_filter_key(&mut self, key: KeyEvent) -> EventResponse {
        match key.code {
            KeyCode::Esc => {
                self.filtering = false;
                self.filter_text.clear();
                self.items.clear_filter();
            }
            KeyCode::Enter => {
                self.filtering = false;
            }
            KeyCode::Up => self.items.select_up(),
            KeyCode::Down => self.items.select_down(),
            KeyCode::PageUp => self.items.page_up(10),
            KeyCode::PageDown => self.items.page_down(10),
            KeyCode::Backspace => {
                self.filter_text.pop();
                self.items.set_filter(self.filter_text.clone());
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.filter_text.clear();
                self.items.clear_filter();
            }
            KeyCode::Char('w') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                trim_last_word(&mut self.filter_text);
                self.items.set_filter(self.filter_text.clone());
            }
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.filter_text.push(c);
                self.items.set_filter(self.filter_text.clone());
            }
            _ => {}
        }
        EventResponse::None
    }
}

fn cache_badge(is_cached: bool) -> &'static str {
    if CONFIG.player.ascii_icons {
        if is_cached {
            "[C]"
        } else {
            "[O]"
        }
    } else if is_cached {
        "[cached]"
    } else {
        "[online]"
    }
}

fn trim_last_word(s: &mut String) {
    while s.ends_with(char::is_whitespace) {
        s.pop();
    }
    while let Some(c) = s.chars().next_back() {
        if c.is_whitespace() {
            break;
        }
        s.pop();
    }
}

impl Screen for PlaylistView {
    fn on_mouse_press(&mut self, e: crossterm::event::MouseEvent, r: &Rect) -> EventResponse {
        let area = screen_area(*r);
        let list_area = if self.show_filter_bar() && area.height >= 4 {
            split_y_start(area, 1)[1]
        } else {
            area
        };
        if let Some(PlayListAction(v, _)) = self.items.on_mouse_press(e, &list_area) {
            self.play_from(v)
        } else {
            EventResponse::None
        }
    }

    fn on_key_press(&mut self, key: KeyEvent, _: &Rect) -> EventResponse {
        if self.filtering {
            return self.handle_filter_key(key);
        }

        if CONFIG.keybindings.matches(KeyAction::Filter, key) {
            self.filtering = true;
            return EventResponse::None;
        }

        if CONFIG.keybindings.matches(KeyAction::QueueNext, key) {
            if let Some(PlayListAction(v, _)) = self.items.select() {
                if let Some(video) = self.videos.get(*v).cloned() {
                    let _ = self.sender.send(SoundAction::PlayNext(video));
                }
            }
            return EventResponse::None;
        }

        if CONFIG.keybindings.matches(KeyAction::QueueAppend, key) {
            if let Some(PlayListAction(v, _)) = self.items.select() {
                if let Some(video) = self.videos.get(*v).cloned() {
                    let _ = self.sender.send(SoundAction::AppendToQueue(video));
                }
            }
            return EventResponse::None;
        }

        if CONFIG.keybindings.matches(KeyAction::Search, key) {
            return ManagerMessage::SearchFrom(Screens::PlaylistViewer).event();
        }

        if let Some(PlayListAction(v, _)) = self.items.on_key_press(key) {
            let idx = *v;
            return self.play_from(idx);
        }

        if key.code == KeyCode::Esc {
            if self.items.is_filtered() {
                self.filter_text.clear();
                self.items.clear_filter();
                return EventResponse::None;
            }
            return ManagerMessage::ChangeState(self.goto).event();
        }

        EventResponse::None
    }

    fn render(&mut self, frame: &mut Frame) {
        let area = screen_area(frame.size());
        if self.show_filter_bar() && area.height >= 4 {
            let [filter_rect, list_rect] = split_y_start(area, 1);
            let theme = CONFIG.player.resolved_styles();
            let prompt = if self.filtering {
                format!(" Filter: {}", self.filter_text)
            } else {
                format!(" Filter: {}  ([/] edit, [Esc] clear)", self.filter_text)
            };
            let display = truncate_ellipsis(&prompt, filter_rect.width as usize);
            frame.render_widget(
                Paragraph::new(display).style(theme.text_searching),
                filter_rect,
            );
            if self.filtering && filter_rect.width > 9 {
                let cursor_offset = (9 + self.filter_text.chars().count())
                    .min(filter_rect.width.saturating_sub(1) as usize);
                frame.set_cursor(filter_rect.x + cursor_offset as u16, filter_rect.y);
            }
            frame.render_widget(&self.items, list_rect);
        } else {
            frame.render_widget(&self.items, area);
        }
    }

    fn handle_global_message(&mut self, m: ManagerMessage) -> EventResponse {
        match m {
            ManagerMessage::Inspect(a, screen, m) => {
                self.playlist_name = a.clone();
                self.filtering = false;
                self.filter_text.clear();
                self.items.clear_filter();
                self.items
                    .set_title(format!(" Inspecting {} ({}) ", to_bidi_string(&a), m.len()));
                self.items
                    .set_empty_message("This playlist is empty".to_string());
                self.goto = screen;
                let db = DATABASE.read();
                self.items.update(
                    m.iter()
                        .enumerate()
                        .map(|(i, video)| {
                            let is_cached = db.iter().any(|x| x.video_id == video.video_id);
                            let badge = cache_badge(is_cached);
                            (
                                format!("{badge} {}", to_bidi_string(&video.to_string())),
                                PlayListAction(i, !is_cached),
                            )
                        })
                        .collect(),
                    0,
                );
                self.videos = m;

                EventResponse::Message(vec![ManagerMessage::ChangeState(Screens::PlaylistViewer)])
            }
            _ => EventResponse::None,
        }
    }

    fn close(&mut self, _: Screens) -> EventResponse {
        self.filtering = false;
        EventResponse::None
    }

    fn open(&mut self) -> EventResponse {
        EventResponse::None
    }

    fn is_text_input_active(&self) -> bool {
        self.filtering
    }

    fn footer_hints(&self) -> String {
        if self.filtering {
            "[Type] Filter tracks  [Up/Down] Move  [Enter] Keep filter  [Esc] Clear".to_string()
        } else {
            let kb = &CONFIG.keybindings;
            format!(
                "[Enter] Play from here  [{}] Play next  [{}] Queue  [{}] Filter  [Esc] Back  [{}] Help",
                kb.label(KeyAction::QueueNext),
                kb.label(KeyAction::QueueAppend),
                kb.label(KeyAction::Filter),
                kb.label(KeyAction::Help),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_video(id: &str, title: &str) -> YoutubeMusicVideoRef {
        YoutubeMusicVideoRef {
            title: title.to_string(),
            author: "Artist".to_string(),
            album: String::new(),
            video_id: id.to_string(),
            duration: "3:00".to_string(),
        }
    }

    #[test]
    fn playlist_view_preserves_full_playlist_and_supports_queue_actions() {
        let (tx, rx) = flume::unbounded();
        let mut view = PlaylistView::new(tx);
        let rect = Rect::new(0, 0, 80, 24);
        let videos = vec![
            sample_video("a", "Alpha"),
            sample_video("b", "Beta"),
            sample_video("c", "Gamma"),
        ];

        view.handle_global_message(ManagerMessage::Inspect(
            "My List".to_string(),
            Screens::Playlist,
            videos.clone(),
        ));

        // Move to index 1 ("Beta") and queue next ('n') + append ('a')
        view.on_key_press(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), &rect);
        view.on_key_press(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE), &rect);
        match rx.try_recv().unwrap() {
            SoundAction::PlayNext(v) => assert_eq!(v.video_id, "b"),
            other => panic!("expected PlayNext, got {other:?}"),
        }

        view.on_key_press(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE), &rect);
        match rx.try_recv().unwrap() {
            SoundAction::AppendToQueue(v) => assert_eq!(v.video_id, "b"),
            other => panic!("expected AppendToQueue, got {other:?}"),
        }

        // Pressing Enter on index 1 sends PlayPlaylistAt with ALL 3 videos and start_index = 1
        view.on_key_press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &rect);
        match rx.try_recv().unwrap() {
            SoundAction::PlayPlaylistAt {
                name,
                videos: sent,
                start_index,
                seek_secs,
            } => {
                assert_eq!(name, "My List");
                assert_eq!(sent.len(), 3);
                assert_eq!(start_index, 1);
                assert_eq!(seek_secs, None);
            }
            other => panic!("expected PlayPlaylistAt, got {other:?}"),
        }
    }

    #[test]
    fn playlist_view_inline_filter_and_escape() {
        let (tx, rx) = flume::unbounded();
        let mut view = PlaylistView::new(tx);
        let rect = Rect::new(0, 0, 80, 24);
        view.handle_global_message(ManagerMessage::Inspect(
            "Mix".to_string(),
            Screens::Playlist,
            vec![sample_video("1", "Sunrise"), sample_video("2", "Midnight")],
        ));

        view.on_key_press(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE), &rect);
        assert!(view.is_text_input_active());
        for c in "mid".chars() {
            view.on_key_press(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE), &rect);
        }
        assert_eq!(view.items.visible_len(), 1);

        // Exit filter keeping selection, then Enter plays original index 1
        view.on_key_press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &rect);
        assert!(!view.is_text_input_active());
        view.on_key_press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &rect);
        match rx.try_recv().unwrap() {
            SoundAction::PlayPlaylistAt { start_index, .. } => assert_eq!(start_index, 1),
            other => panic!("expected PlayPlaylistAt, got {other:?}"),
        }
    }
}
