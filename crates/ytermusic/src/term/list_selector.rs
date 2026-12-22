use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Style,
    text::Text,
    widgets::{Block, Borders, List, ListItem, ListState, StatefulWidget},
};

use crate::consts::CONFIG;

#[derive(Default)]
pub struct ListSelector {
    pub list_size: usize,
    current_position: usize,
    scroll_position: usize,
}

impl ListSelector {
    pub fn get_item_frame(&self, height: usize) -> (usize, usize) {
        let height = height.saturating_sub(2); // Remove the borders
        if self.list_size == 0 || height == 0 {
            return (0, 0);
        }
        // Add a little offset when the list is full
        let start = self.scroll_position.saturating_sub(3);
        let length = self.list_size;
        let length_after_start = length.saturating_sub(start);
        // Tries to take all the space left if length_after_start is smaller than height
        let start = start.saturating_sub(height.saturating_sub(length_after_start));
        (
            start.min(self.list_size),
            (start + height).min(self.list_size),
        )
    }

    #[allow(dead_code)]
    pub fn get_relative_position(&self) -> isize {
        //Supposing you don't have more than 2^32-1 songs on a 64bit computer. Even if so, panics after.
        match self.scroll_position.cmp(&self.current_position) {
            std::cmp::Ordering::Less => {
                let pos = (self.current_position - self.scroll_position) as isize;
                -pos
            }
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => (self.scroll_position - self.current_position) as isize,
        }
    }

    pub fn is_scrolling(&self) -> bool {
        self.scroll_position != self.current_position
    }

    pub fn click_on(&mut self, y_position: usize, height: usize) -> Option<usize> {
        let (a, b) = self.get_item_frame(height);
        (a..b)
            .enumerate()
            .find(|(i, _)| *i == y_position)
            .map(|(_, w)| w)
    }

    pub fn play(&mut self) -> Option<usize> {
        if self.list_size == 0 {
            return None;
        }
        self.current_position = self.scroll_position;
        self.select()
    }

    pub fn scroll_down(&mut self) {
        if self.list_size == 0 {
            self.scroll_position = 0;
            return;
        }
        self.scroll_to(self.scroll_position.saturating_add(1));
    }

    pub fn scroll_up(&mut self) {
        if self.list_size == 0 {
            self.scroll_position = 0;
            return;
        }
        self.scroll_to(self.scroll_position.saturating_sub(1));
    }

    pub fn scroll_to(&mut self, position: usize) {
        self.scroll_position = position.min(self.list_size.saturating_sub(1));
    }

    #[allow(dead_code)]
    pub fn scroll_position(&self) -> usize {
        self.scroll_position
    }

    #[allow(dead_code)]
    pub fn page_up(&mut self, step: usize) {
        if self.list_size == 0 {
            self.scroll_position = 0;
            return;
        }
        self.scroll_to(self.scroll_position.saturating_sub(step.max(1)));
    }

    #[allow(dead_code)]
    pub fn page_down(&mut self, step: usize) {
        if self.list_size == 0 {
            self.scroll_position = 0;
            return;
        }
        self.scroll_to(self.scroll_position.saturating_add(step.max(1)));
    }

    #[allow(dead_code)]
    pub fn scroll_home(&mut self) {
        self.scroll_to(0);
    }

    #[allow(dead_code)]
    pub fn scroll_end(&mut self) {
        self.scroll_to(self.list_size.saturating_sub(1));
    }

    /// Returns the terminal Y coordinate of the focused row inside `area`,
    /// or `None` if the list is empty or `area` has no interior rows.
    #[allow(dead_code)]
    pub fn selected_screen_row(&self, area: Rect) -> Option<u16> {
        if self.list_size == 0 || area.height < 3 {
            return None;
        }
        let (start, end) = self.get_item_frame(area.height as usize);
        if self.scroll_position < start || self.scroll_position >= end {
            return None;
        }
        let offset = (self.scroll_position - start) as u16;
        let row = area.y.saturating_add(1).saturating_add(offset);
        if row < area.y.saturating_add(area.height.saturating_sub(1)) {
            Some(row)
        } else {
            None
        }
    }

    pub fn select(&self) -> Option<usize> {
        if self.current_position < self.list_size {
            Some(self.current_position)
        } else {
            None
        }
    }

    pub fn update(&mut self, list_size: usize, current: usize) {
        if !self.is_scrolling() {
            self.scroll_position = current;
        }
        self.current_position = current;
        self.list_size = list_size;
        self.current_position = self.current_position.min(self.list_size.saturating_sub(1));
        self.scroll_position = self.scroll_position.min(self.list_size.saturating_sub(1));
    }

    pub fn render(
        &self,
        area: Rect,
        buf: &mut Buffer,
        style_fn: impl Fn(usize, bool, bool) -> (Style, String),
        render_title: &str,
    ) {
        let (a, b) = self.get_item_frame(area.height as usize);
        let theme = CONFIG.player.resolved_styles();
        StatefulWidget::render(
            List::new(
                (a..b)
                    .map(|i| {
                        let (style, text) =
                            style_fn(i, self.current_position == i, self.scroll_position == i);
                        ListItem::new(Text::from(text)).style(style)
                    })
                    .collect::<Vec<_>>(),
            )
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(theme.text_next)
                    .title(render_title),
            ),
            area,
            buf,
            &mut ListState::default(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_list_selector_is_safe() {
        let mut sel = ListSelector::default();
        sel.scroll_up();
        sel.scroll_down();
        sel.page_up(5);
        sel.page_down(5);
        sel.scroll_home();
        sel.scroll_end();
        assert_eq!(sel.scroll_position(), 0);
        assert_eq!(sel.play(), None);
        assert_eq!(sel.get_item_frame(10), (0, 0));
        assert_eq!(sel.selected_screen_row(Rect::new(0, 0, 40, 10)), None);
    }

    #[test]
    fn selected_screen_row_tracks_scroll_within_area() {
        let mut sel = ListSelector::default();
        sel.update(20, 0);
        let area = Rect::new(0, 2, 40, 10); // inner rows: y = 3..=10 (8 rows)
        assert_eq!(sel.selected_screen_row(area), Some(3));

        sel.page_down(6);
        assert_eq!(sel.scroll_position(), 6);
        let (start, _) = sel.get_item_frame(area.height as usize);
        assert_eq!(sel.selected_screen_row(area), Some(3 + (6 - start) as u16));

        sel.scroll_end();
        assert_eq!(sel.scroll_position(), 19);
        assert_eq!(sel.selected_screen_row(area), Some(10));

        // Tiny area (< 3 rows) returns None
        assert_eq!(sel.selected_screen_row(Rect::new(0, 0, 20, 2)), None);
    }
}
