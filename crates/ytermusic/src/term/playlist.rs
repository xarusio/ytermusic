use std::sync::atomic::AtomicBool;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use flume::Sender;
use log::error;
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    widgets::Paragraph,
    Frame,
};
use ytpapi2::YoutubeMusicVideoRef;

use crate::{
    config::KeyAction,
    consts::{CACHE_DIR, CONFIG},
    structures::sound_action::SoundAction,
    utils::{invert, to_bidi_string, truncate_ellipsis},
    DATABASE,
};

use super::{
    item_list::{ListItem, ListItemAction},
    screen_area, split_y_start, EventResponse, ManagerMessage, Screen, Screens,
};

#[derive(Clone)]
pub enum ChooserAction {
    Play(PlayListEntry),
    ResumeSession(database::SessionState),
}

impl ListItemAction for ChooserAction {
    fn render_style(&self, _: &str, selected: bool) -> Style {
        let base = match self {
            Self::Play(_) => CONFIG.player.resolved_styles().text_next,
            Self::ResumeSession(_) => CONFIG
                .player
                .resolved_styles()
                .text_next
                .add_modifier(Modifier::BOLD),
        };
        if selected {
            invert(base)
        } else {
            base
        }
    }
}

pub struct Chooser {
    pub item_list: ListItem<ChooserAction>,
    pub goto: Screens,
    pub action_sender: Sender<SoundAction>,
    filtering: bool,
    filter_text: String,
    session_resume_added: bool,
}

#[derive(Clone)]
pub struct PlayListEntry {
    pub name: String,
    pub videos: Vec<YoutubeMusicVideoRef>,
    pub text_to_show: String,
}

impl PlayListEntry {
    pub fn new(name: String, videos: Vec<YoutubeMusicVideoRef>) -> Self {
        let pinned = database::is_playlist_pinned(&CACHE_DIR, &name);
        Self {
            text_to_show: format_playlist_with_pin(&name, &videos, pinned),
            name,
            videos,
        }
    }
}

pub fn format_playlist(name: &str, videos: &[YoutubeMusicVideoRef]) -> String {
    let db = DATABASE.read();
    let local_videos = videos
        .iter()
        .filter(|x| db.iter().any(|y| x.video_id == y.video_id))
        .count();
    let pct = if videos.is_empty() {
        0
    } else {
        (local_videos * 100 / videos.len()) as u8
    };
    format!(
        "{}     ({}/{} {}%)",
        to_bidi_string(name),
        local_videos,
        videos.len(),
        pct
    )
}

fn format_playlist_with_pin(name: &str, videos: &[YoutubeMusicVideoRef], pinned: bool) -> String {
    let base = format_playlist(name, videos);
    if pinned {
        format!("[PIN] {base}")
    } else {
        base
    }
}

impl Screen for Chooser {
    fn on_mouse_press(
        &mut self,
        mouse_event: crossterm::event::MouseEvent,
        frame_data: &Rect,
    ) -> EventResponse {
        let area = screen_area(*frame_data);
        let list_area = if self.show_filter_bar() && area.height >= 4 {
            split_y_start(area, 1)[1]
        } else {
            area
        };
        if let Some(action) = self.item_list.on_mouse_press(mouse_event, &list_area) {
            return self.activate_action(action);
        }
        EventResponse::None
    }

    fn on_key_press(&mut self, key: KeyEvent, _: &Rect) -> EventResponse {
        if self.filtering {
            return self.handle_filter_key(key);
        }

        if CONFIG.keybindings.matches(KeyAction::Filter, key) {
            self.filtering = true;
            return EventResponse::None;
        }

        if CONFIG.keybindings.matches(KeyAction::InspectPlaylist, key) {
            if let Some(ChooserAction::Play(a)) = self.item_list.select().cloned() {
                return EventResponse::Message(vec![ManagerMessage::Inspect(
                    a.name,
                    Screens::Playlist,
                    a.videos,
                )
                .pass_to(Screens::PlaylistViewer)]);
            }
            return EventResponse::None;
        }

        if CONFIG.keybindings.matches(KeyAction::PinPlaylist, key) {
            if let Some(ChooserAction::Play(entry)) = self.item_list.select().cloned() {
                let video_ids: Vec<String> =
                    entry.videos.iter().map(|v| v.video_id.clone()).collect();
                match database::toggle_pin_playlist(&CACHE_DIR, &entry.name, &video_ids) {
                    Ok(pinned) => {
                        let new_label =
                            format_playlist_with_pin(&entry.name, &entry.videos, pinned);
                        self.item_list.update_item_label(
                            |a| matches!(a, ChooserAction::Play(p) if p.name == entry.name),
                            new_label,
                        );
                        let msg = if pinned {
                            format!("Pinned '{}' for offline", entry.name)
                        } else {
                            format!("Unpinned '{}'", entry.name)
                        };
                        return ManagerMessage::Toast(msg).event();
                    }
                    Err(e) => {
                        error!("Failed to toggle playlist pin for {}: {e}", entry.name);
                        return ManagerMessage::Toast(format!("Failed to toggle pin: {e}")).event();
                    }
                }
            }
            return EventResponse::None;
        }

        if CONFIG.keybindings.matches(KeyAction::Search, key) {
            return ManagerMessage::SearchFrom(Screens::Playlist).event();
        }

        if let Some(action) = self.item_list.on_key_press(key).cloned() {
            return self.activate_action(action);
        }

        if key.code == KeyCode::Esc {
            if self.item_list.is_filtered() {
                self.filter_text.clear();
                self.item_list.clear_filter();
                return EventResponse::None;
            }
            return ManagerMessage::ChangeState(Screens::MusicPlayer).event();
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
            frame.render_widget(&self.item_list, list_rect);
        } else {
            frame.render_widget(&self.item_list, area);
        }
    }

    fn handle_global_message(&mut self, message: super::ManagerMessage) -> EventResponse {
        match message {
            ManagerMessage::AddElementToChooser(a) => {
                self.add_element(a);
            }
            ManagerMessage::AddSessionResumeToChooser(session) => {
                if !self.session_resume_added && !session.queue.is_empty() {
                    let playlist_label = session.playlist_name.as_deref().unwrap_or("Last Queue");
                    let track_label = session
                        .queue
                        .get(session.current_index)
                        .or_else(|| session.queue.first())
                        .map(|v| to_bidi_string(&v.title))
                        .unwrap_or_else(|| format!("{} tracks", session.queue.len()));
                    let label = format!(
                        "Resume last session: {} ({})",
                        to_bidi_string(playlist_label),
                        track_label
                    );
                    self.item_list
                        .insert_front((label, ChooserAction::ResumeSession(session)));
                    self.session_resume_added = true;
                }
            }
            ManagerMessage::SetApiStatus(status) => {
                let msg = if status.is_empty() {
                    "No playlists available".to_string()
                } else {
                    status
                };
                self.item_list.set_empty_message(msg);
            }
            _ => {}
        }
        EventResponse::None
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
            "[Type] Filter playlists  [Up/Down] Move  [Enter] Keep filter  [Esc] Clear".to_string()
        } else {
            let kb = &CONFIG.keybindings;
            format!(
                "[Enter] Play/Inspect  [{}] Inspect  [{}] Filter  [{}] Pin  [{}] Search  [{}] Help  [{}] Quit",
                kb.label(KeyAction::InspectPlaylist),
                kb.label(KeyAction::Filter),
                kb.label(KeyAction::PinPlaylist),
                kb.label(KeyAction::Search),
                kb.label(KeyAction::Help),
                kb.label(KeyAction::Quit),
            )
        }
    }
}

pub static PLAYER_RUNNING: AtomicBool = AtomicBool::new(false);

impl Chooser {
    #[allow(dead_code)]
    pub fn new(action_sender: Sender<SoundAction>) -> Self {
        let mut item_list = ListItem::new(" Choose a playlist ".to_owned());
        item_list.set_empty_message("Fetching playlists...".to_string());
        Self {
            item_list,
            goto: Screens::MusicPlayer,
            action_sender,
            filtering: false,
            filter_text: String::new(),
            session_resume_added: false,
        }
    }

    fn show_filter_bar(&self) -> bool {
        self.filtering || !self.filter_text.is_empty()
    }

    fn activate_action(&mut self, action: ChooserAction) -> EventResponse {
        match action {
            ChooserAction::ResumeSession(session) => {
                let _ = self
                    .action_sender
                    .send(SoundAction::RestoreSession(session));
                EventResponse::Message(vec![ManagerMessage::PlayerFrom(Screens::Playlist)])
            }
            ChooserAction::Play(a) => {
                if PLAYER_RUNNING.load(std::sync::atomic::Ordering::SeqCst) {
                    return EventResponse::Message(vec![ManagerMessage::Inspect(
                        a.name,
                        Screens::Playlist,
                        a.videos,
                    )
                    .pass_to(Screens::PlaylistViewer)]);
                }
                self.play(&a);
                EventResponse::Message(vec![ManagerMessage::PlayerFrom(Screens::Playlist)])
            }
        }
    }

    fn handle_filter_key(&mut self, key: KeyEvent) -> EventResponse {
        match key.code {
            KeyCode::Esc => {
                self.filtering = false;
                self.filter_text.clear();
                self.item_list.clear_filter();
            }
            KeyCode::Enter => {
                self.filtering = false;
            }
            KeyCode::Up => self.item_list.select_up(),
            KeyCode::Down => self.item_list.select_down(),
            KeyCode::PageUp => self.item_list.page_up(10),
            KeyCode::PageDown => self.item_list.page_down(10),
            KeyCode::Backspace => {
                self.filter_text.pop();
                self.item_list.set_filter(self.filter_text.clone());
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.filter_text.clear();
                self.item_list.clear_filter();
            }
            KeyCode::Char('w') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                trim_last_word(&mut self.filter_text);
                self.item_list.set_filter(self.filter_text.clone());
            }
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.filter_text.push(c);
                self.item_list.set_filter(self.filter_text.clone());
            }
            _ => {}
        }
        EventResponse::None
    }

    fn play(&mut self, a: &PlayListEntry) {
        let _ = self.action_sender.send(SoundAction::PlayPlaylistAt {
            name: a.name.clone(),
            videos: a.videos.clone(),
            start_index: 0,
            seek_secs: None,
        });
    }

    fn add_element(&mut self, element: (String, Vec<YoutubeMusicVideoRef>)) {
        let entry = PlayListEntry::new(element.0, element.1);
        self.item_list
            .add_element((entry.text_to_show.clone(), ChooserAction::Play(entry)));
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
    fn chooser_inline_filter_inspect_and_session_resume() {
        let (tx, rx) = flume::unbounded();
        let mut chooser = Chooser::new(tx);
        let rect = Rect::new(0, 0, 80, 24);

        chooser.handle_global_message(ManagerMessage::AddElementToChooser((
            "Chill Mix".to_string(),
            vec![sample_video("v1", "Song 1")],
        )));
        chooser.handle_global_message(ManagerMessage::AddElementToChooser((
            "Rock Mix".to_string(),
            vec![sample_video("v2", "Song 2")],
        )));

        // Enter filter mode with '/'
        chooser.on_key_press(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE), &rect);
        assert!(chooser.is_text_input_active());
        for c in "rock".chars() {
            chooser.on_key_press(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE), &rect);
        }
        assert_eq!(chooser.item_list.visible_len(), 1);

        // Enter exits filter mode keeping selection
        chooser.on_key_press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &rect);
        assert!(!chooser.is_text_input_active());
        assert!(chooser.item_list.is_filtered());

        // 'i' inspects the filtered playlist ("Rock Mix")
        let resp =
            chooser.on_key_press(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE), &rect);
        assert!(matches!(
            resp,
            EventResponse::Message(msgs)
                if matches!(msgs.first(), Some(ManagerMessage::PassTo(Screens::PlaylistViewer, _)))
        ));

        // Esc clears active filter before leaving screen
        let esc1 = chooser.on_key_press(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &rect);
        assert!(matches!(esc1, EventResponse::None));
        assert!(!chooser.item_list.is_filtered());
        assert_eq!(chooser.item_list.visible_len(), 2);

        // Session resume entry inserts at front and dispatches RestoreSession
        let session = database::SessionState {
            volume: 60,
            muted: false,
            shuffle: false,
            repeat_mode: "off".to_string(),
            autoplay: false,
            playlist_name: Some("Chill Mix".to_string()),
            queue: vec![sample_video("v1", "Song 1")],
            current_index: 0,
            elapsed_secs: 42,
            audio_device: None,
        };
        chooser.handle_global_message(ManagerMessage::AddSessionResumeToChooser(session));
        assert_eq!(chooser.item_list.len(), 3);
        chooser.item_list.select_home();
        let resume_resp =
            chooser.on_key_press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &rect);
        assert!(matches!(
            resume_resp,
            EventResponse::Message(msgs)
                if matches!(msgs.first(), Some(ManagerMessage::PlayerFrom(Screens::Playlist)))
        ));
        assert!(matches!(
            rx.try_recv().unwrap(),
            SoundAction::RestoreSession(_)
        ));
    }
}
