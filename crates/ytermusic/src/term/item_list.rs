use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEventKind};
use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Rect},
    style::Style,
    text::Text,
    widgets::{Block, Borders, List, ListState, Paragraph, StatefulWidget, Widget, Wrap},
};

use crate::{consts::CONFIG, utils::truncate_ellipsis};

use super::{rect_contains, relative_pos};

pub trait ListItemAction {
    fn render_style(&self, string: &str, selected: bool) -> Style;
}

pub struct ListItem<Action> {
    list: Vec<(String, Action)>,
    current_position: usize,
    title: String,
    filter: String,
    empty_message: String,
}

impl<Action> Default for ListItem<Action> {
    fn default() -> Self {
        Self {
            list: Default::default(),
            current_position: Default::default(),
            title: Default::default(),
            filter: String::new(),
            empty_message: String::new(),
        }
    }
}

#[allow(dead_code)]
impl<Action: Clone> ListItem<Action> {
    pub fn new(title: String) -> Self {
        Self {
            list: Default::default(),
            current_position: Default::default(),
            title,
            filter: String::new(),
            empty_message: String::new(),
        }
    }

    fn visible_entries(&self) -> Vec<(usize, &(String, Action))> {
        if self.filter.is_empty() {
            return self.list.iter().enumerate().collect();
        }
        let needle = self.filter.to_lowercase();
        self.list
            .iter()
            .filter(|(label, _)| label.to_lowercase().contains(&needle))
            .enumerate()
            .collect()
    }

    fn clamp_position(&mut self) {
        let len = self.visible_len();
        self.current_position = self.current_position.min(len.saturating_sub(1));
    }

    pub fn set_filter(&mut self, filter: impl Into<String>) {
        self.filter = filter.into();
        self.clamp_position();
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn clear_filter(&mut self) {
        self.filter.clear();
        self.clamp_position();
    }

    pub fn is_filtered(&self) -> bool {
        !self.filter.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn visible_len(&self) -> usize {
        if self.filter.is_empty() {
            return self.list.len();
        }
        let needle = self.filter.to_lowercase();
        self.list
            .iter()
            .filter(|(label, _)| label.to_lowercase().contains(&needle))
            .count()
    }

    pub fn set_empty_message(&mut self, msg: String) {
        self.empty_message = msg;
    }

    pub fn insert_front(&mut self, element: (String, Action)) {
        self.list.insert(0, element);
        if self.current_position > 0 {
            self.current_position += 1;
        }
        self.clamp_position();
    }

    pub fn update_item_label<F>(&mut self, mut predicate: F, new_label: String) -> bool
    where
        F: FnMut(&Action) -> bool,
    {
        if let Some((label, _)) = self.list.iter_mut().find(|(_, action)| predicate(action)) {
            *label = new_label;
            self.clamp_position();
            return true;
        }
        false
    }

    pub fn selected_screen_row(&self, area: Rect) -> Option<u16> {
        if self.visible_len() == 0 || area.height < 3 {
            return None;
        }
        let frame = self.get_item_frame(area.height as usize);
        let offset = frame
            .iter()
            .position(|(visible_idx, _)| *visible_idx == self.current_position)?;
        let row = area.y.saturating_add(1).saturating_add(offset as u16);
        if row < area.y.saturating_add(area.height.saturating_sub(1)) {
            Some(row)
        } else {
            None
        }
    }

    pub fn on_mouse_press(
        &mut self,
        mouse_event: crossterm::event::MouseEvent,
        frame_data: &Rect,
    ) -> Option<Action> {
        if let MouseEventKind::Down(_) = mouse_event.kind {
            let x = mouse_event.column;
            let y = mouse_event.row;
            if rect_contains(frame_data, x, y, 1) {
                let (_, y) = relative_pos(frame_data, x, y, 1);
                if let Some((i, b)) = self
                    .get_item_frame(frame_data.height as usize)
                    .get(y as usize)
                    .map(|(a, (_, c))| (*a, c.clone()))
                {
                    self.current_position = i;
                    return Some(b);
                }
            }
        } else if let MouseEventKind::ScrollDown = &mouse_event.kind {
            self.select_down();
        } else if let MouseEventKind::ScrollUp = &mouse_event.kind {
            self.select_up();
        }
        None
    }

    pub fn on_key_press(&mut self, key: KeyEvent) -> Option<&Action> {
        let has_ctrl_or_alt = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Enter => {
                if let Some(a) = self.select() {
                    return Some(a);
                }
            }
            KeyCode::Up => self.select_up(),
            KeyCode::Down => self.select_down(),
            KeyCode::Char('+') | KeyCode::Char('k') if !has_ctrl_or_alt => self.select_up(),
            KeyCode::Char('-') | KeyCode::Char('j') if !has_ctrl_or_alt => self.select_down(),
            KeyCode::PageUp => self.page_up(10),
            KeyCode::PageDown => self.page_down(10),
            KeyCode::Home => self.select_home(),
            KeyCode::End => self.select_end(),
            KeyCode::Char('g') if key.modifiers == KeyModifiers::NONE => self.select_home(),
            KeyCode::Char('G') if !has_ctrl_or_alt => self.select_end(),
            _ => {}
        }
        None
    }

    /// Navigation handler for text-input screens like Search: handles ONLY
    /// `Up`, `Down`, `PageUp`, `PageDown`, and `Enter`, never hijacking
    /// printable characters (`j`, `k`, `+`, `-`, `g`, `G`) or `Home`/`End`.
    pub fn on_search_nav_key(&mut self, key: KeyEvent) -> Option<&Action> {
        match key.code {
            KeyCode::Enter => {
                if let Some(a) = self.select() {
                    return Some(a);
                }
            }
            KeyCode::Up => self.select_up(),
            KeyCode::Down => self.select_down(),
            KeyCode::PageUp => self.page_up(10),
            KeyCode::PageDown => self.page_down(10),
            _ => {}
        }
        None
    }

    pub fn get_item_frame(&self, height: usize) -> Vec<(usize, &(String, Action))> {
        let height = height.saturating_sub(2); // Remove the borders
        let visible = self.visible_entries();
        let length = visible.len();
        if length == 0 || height == 0 {
            return Vec::new();
        }
        // Add a little offset when the list is full
        let start = self.current_position.saturating_sub(3);
        let length_after_start = length.saturating_sub(start);
        // Tries to take all the space left if length_after_start is smaller than height
        let start = start.saturating_sub(height.saturating_sub(length_after_start));
        visible.into_iter().skip(start).take(height).collect()
    }

    pub fn click_on(&mut self, y_position: usize, height: usize) -> Option<(usize, &Action)> {
        self.get_item_frame(height)
            .iter()
            .enumerate()
            .find(|(i, _)| *i == y_position)
            .map(|(_, w)| (w.0, &w.1 .1))
    }

    pub fn select(&self) -> Option<&Action> {
        if self.filter.is_empty() {
            return self
                .list
                .get(self.current_position)
                .map(|(_, action)| action);
        }
        let needle = self.filter.to_lowercase();
        self.list
            .iter()
            .filter(|(label, _)| label.to_lowercase().contains(&needle))
            .nth(self.current_position)
            .map(|(_, action)| action)
    }

    pub fn select_down(&mut self) {
        let len = self.visible_len();
        if len == 0 {
            self.current_position = 0;
            return;
        }
        if self.current_position >= len - 1 {
            self.select_to(0);
        } else {
            self.select_to(self.current_position.saturating_add(1));
        }
    }

    pub fn select_up(&mut self) {
        let len = self.visible_len();
        if len == 0 {
            self.current_position = 0;
            return;
        }
        if self.current_position == 0 {
            self.select_to(len - 1);
        } else {
            self.select_to(self.current_position.saturating_sub(1));
        }
    }

    pub fn page_up(&mut self, step: usize) {
        if self.visible_len() == 0 {
            self.current_position = 0;
            return;
        }
        self.select_to(self.current_position.saturating_sub(step.max(1)));
    }

    pub fn page_down(&mut self, step: usize) {
        if self.visible_len() == 0 {
            self.current_position = 0;
            return;
        }
        self.select_to(self.current_position.saturating_add(step.max(1)));
    }

    pub fn select_home(&mut self) {
        self.current_position = 0;
    }

    pub fn select_end(&mut self) {
        let len = self.visible_len();
        self.current_position = len.saturating_sub(1);
    }

    pub fn select_to(&mut self, position: usize) {
        self.current_position = position.min(self.visible_len().saturating_sub(1));
    }

    pub fn update(&mut self, list: Vec<(String, Action)>, current: usize) {
        self.list = list;
        self.current_position = current.min(self.visible_len().saturating_sub(1));
    }

    pub fn update_contents(&mut self, list: Vec<(String, Action)>) {
        self.list = list;
        self.clamp_position();
    }

    pub fn clear(&mut self) {
        self.list.clear();
        self.current_position = 0;
    }

    pub fn add_element(&mut self, element: (String, Action)) {
        self.list.push(element);
    }

    pub fn set_title(&mut self, a: String) {
        self.title = a;
    }

    pub fn current_position(&self) -> usize {
        self.current_position
    }
}

impl<Action: ListItemAction + Clone> Widget for &ListItem<Action> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let theme = CONFIG.player.resolved_styles();
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(theme.text_next)
            .title(self.title.as_str());

        let visible_frame = self.get_item_frame(area.height as usize);
        if visible_frame.is_empty() {
            let empty_text = if !self.filter.is_empty() {
                format!("No matches for '{}'", self.filter)
            } else {
                self.empty_message.clone()
            };
            Paragraph::new(empty_text)
                .style(theme.text_next)
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true })
                .block(block)
                .render(area, buf);
            return;
        }

        let inner_width = area.width.saturating_sub(2) as usize;
        StatefulWidget::render(
            List::new(
                visible_frame
                    .iter()
                    .map(|(i, (string, action))| {
                        let selected = self.current_position == *i;
                        let style = action.render_style(string, selected);
                        let prefix = if selected { "> " } else { "  " };
                        let line = format!("{prefix}{string}");
                        let display = if inner_width > 0 {
                            truncate_ellipsis(&line, inner_width)
                        } else {
                            String::new()
                        };
                        ratatui::widgets::ListItem::new(Text::from(display)).style(style)
                    })
                    .collect::<Vec<_>>(),
            )
            .block(block),
            area,
            buf,
            &mut ListState::default(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct DummyAction(usize);

    impl ListItemAction for DummyAction {
        fn render_style(&self, _: &str, _: bool) -> Style {
            Style::default()
        }
    }

    fn sample_list(count: usize) -> ListItem<DummyAction> {
        let mut list = ListItem::new(" Test ".to_string());
        for i in 0..count {
            list.add_element((format!("Item {i:02}"), DummyAction(i)));
        }
        list
    }

    #[test]
    fn empty_list_navigation_never_panics() {
        let mut list: ListItem<DummyAction> = ListItem::new(" Empty ".to_string());
        list.select_up();
        list.select_down();
        list.page_up(10);
        list.page_down(10);
        list.select_home();
        list.select_end();
        assert_eq!(list.current_position(), 0);
        assert_eq!(list.select(), None);
        assert_eq!(list.selected_screen_row(Rect::new(0, 0, 40, 10)), None);
    }

    #[test]
    fn fast_navigation_page_home_end_and_wrap() {
        let mut list = sample_list(25);
        assert_eq!(list.select(), Some(&DummyAction(0)));

        // Wrap around upwards from 0 -> last
        list.select_up();
        assert_eq!(list.select(), Some(&DummyAction(24)));

        // Wrap around downwards from last -> 0
        list.select_down();
        assert_eq!(list.select(), Some(&DummyAction(0)));

        list.page_down(10);
        assert_eq!(list.select(), Some(&DummyAction(10)));

        list.page_down(100);
        assert_eq!(list.select(), Some(&DummyAction(24)));

        list.page_up(5);
        assert_eq!(list.select(), Some(&DummyAction(19)));

        list.on_key_press(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
        assert_eq!(list.select(), Some(&DummyAction(0)));

        list.on_key_press(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT));
        assert_eq!(list.select(), Some(&DummyAction(24)));

        list.on_key_press(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
        assert_eq!(list.select(), Some(&DummyAction(0)));

        list.on_key_press(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        assert_eq!(list.select(), Some(&DummyAction(24)));
    }

    #[test]
    fn filtering_and_selection_returns_underlying_action() {
        let mut list = ListItem::new(" Playlists ".to_string());
        list.add_element(("Chill Beats".to_string(), DummyAction(1)));
        list.add_element(("Rock Classics".to_string(), DummyAction(2)));
        list.add_element(("Chill Lo-Fi".to_string(), DummyAction(3)));

        assert!(!list.is_filtered());
        assert_eq!(list.len(), 3);
        assert_eq!(list.visible_len(), 3);

        list.set_filter("CHILL");
        assert!(list.is_filtered());
        assert_eq!(list.len(), 3);
        assert_eq!(list.visible_len(), 2);
        assert_eq!(list.select(), Some(&DummyAction(1)));

        list.select_down();
        assert_eq!(list.select(), Some(&DummyAction(3)));

        // No-match filter stays panic-free
        list.set_filter("nonexistent");
        assert_eq!(list.visible_len(), 0);
        assert_eq!(list.select(), None);
        list.select_up();
        list.select_down();

        list.clear_filter();
        assert!(!list.is_filtered());
        assert_eq!(list.visible_len(), 3);
    }

    #[test]
    fn on_search_nav_key_ignores_printable_nav_letters_and_home_end() {
        let mut list = sample_list(5);
        for key in [
            KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('+'), KeyModifiers::SHIFT),
            KeyEvent::new(KeyCode::Char('-'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT),
            KeyEvent::new(KeyCode::Home, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::End, KeyModifiers::NONE),
        ] {
            assert_eq!(list.on_search_nav_key(key), None);
            assert_eq!(list.current_position(), 0);
        }

        // Arrow keys, PageDown/PageUp, and Enter work
        assert_eq!(
            list.on_search_nav_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
            None
        );
        assert_eq!(list.current_position(), 1);
        assert_eq!(
            list.on_search_nav_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            Some(&DummyAction(1))
        );
    }
}
