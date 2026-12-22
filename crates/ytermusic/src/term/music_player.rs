use common_structs::{AppStatus, MusicDownloadStatus, RepeatMode};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEventKind};
use ratatui::{
    layout::Rect,
    widgets::{Block, Borders, Gauge, List, ListItem, Paragraph},
};
use ytpapi2::{LikeStatus, YoutubeMusicVideoRef};

use crate::{
    config::KeyAction,
    consts::CONFIG,
    structures::{
        app_status::{AppStatusExt, MusicDownloadStatusExt},
        sound_action::SoundAction,
    },
    systems::{player::PlayerState, DOWNLOAD_MANAGER},
    tasks::api,
    utils::{invert, to_bidi_string, truncate_ellipsis},
};

use super::{
    rect_contains, relative_pos, screen_area, split_x, split_y, split_y_start,
    vertical_gauge::VerticalGauge, EventResponse, ManagerMessage, Screen, Screens,
};

/// Minimum terminal width at which the right-hand 10-column volume gauge is shown.
pub const MIN_VOLUME_SLIDER_WIDTH: u16 = 55;

/// Shared layout predicate used by both rendering and mouse hit-testing so the volume
/// gauge and hit boxes stay 100% in sync.
pub fn should_show_volume_slider(area_width: u16, volume_slider_enabled: bool) -> bool {
    volume_slider_enabled && area_width >= MIN_VOLUME_SLIDER_WIDTH
}

/// Pure helper that formats the progress bar title with explicit non-color state badges.
#[allow(clippy::too_many_arguments)]
pub fn format_progress_title(
    is_buffering: bool,
    is_paused: bool,
    is_stopped: bool,
    shuffle_enabled: bool,
    repeat_mode: RepeatMode,
    autoplay_enabled: bool,
    like_status: Option<LikeStatus>,
    is_muted: bool,
    volume_percent: u8,
    show_volume: bool,
    ascii_icons: bool,
    track_label: Option<&str>,
) -> String {
    let mut badges: Vec<String> = Vec::new();
    let state = if is_buffering {
        "[BUFFERING]"
    } else if is_stopped {
        "[STOPPED]"
    } else if is_paused {
        "[PAUSED]"
    } else {
        "[PLAYING]"
    };
    badges.push(state.to_string());

    if shuffle_enabled {
        badges.push("[SHUF]".to_string());
    }
    let repeat_badge = repeat_mode.badge();
    if !repeat_badge.is_empty() {
        badges.push(format!("[{repeat_badge}]"));
    }
    if autoplay_enabled {
        badges.push("[AUTO]".to_string());
    }
    match like_status {
        Some(LikeStatus::Like) => {
            badges.push(if ascii_icons { "[+]" } else { "[♥]" }.to_string());
        }
        Some(LikeStatus::Dislike) => {
            badges.push("[-]".to_string());
        }
        _ => {}
    }
    if is_muted {
        badges.push("[MUTE]".to_string());
    } else if !show_volume {
        badges.push(format!("Vol: {volume_percent}%"));
    }

    let label = track_label.unwrap_or("No music playing");
    format!(" {} {} ", badges.join(" "), label)
}

/// Resolves the focused queue index, returning `None` if the list is empty, the cursor is out
/// of bounds, or an active filter excludes `scroll_position` (e.g. 0 matching tracks).
pub fn resolve_focused_queue_index(
    list_len: usize,
    scroll_position: usize,
    filter_active: bool,
    matches: &[usize],
) -> Option<usize> {
    if list_len == 0 || scroll_position >= list_len {
        return None;
    }
    if filter_active && !matches.contains(&scroll_position) {
        return None;
    }
    Some(scroll_position)
}

fn filtered_window(total: usize, selected_pos: usize, height: usize) -> (usize, usize) {
    let inner_height = height.saturating_sub(2);
    if total == 0 || inner_height == 0 {
        return (0, 0);
    }
    let start = selected_pos.saturating_sub(3);
    let length_after_start = total.saturating_sub(start);
    let start = start.saturating_sub(inner_height.saturating_sub(length_after_start));
    (start.min(total), (start + inner_height).min(total))
}

impl PlayerState {
    pub fn activate(&mut self, index: usize) {
        match index.cmp(&self.current) {
            std::cmp::Ordering::Less => {
                SoundAction::Previous(self.current - index).apply_sound_action(self);
            }
            std::cmp::Ordering::Equal => {
                SoundAction::PlayPause.apply_sound_action(self);
            }
            std::cmp::Ordering::Greater => {
                SoundAction::Next(index - self.current).apply_sound_action(self)
            }
        }
    }

    fn is_filter_active(&self) -> bool {
        !self.queue_filter.trim().is_empty()
    }

    fn active_focused_index(&self) -> Option<usize> {
        let filter_active = self.is_filter_active();
        let matches = if filter_active {
            self.matching_queue_indices()
        } else {
            Vec::new()
        };
        resolve_focused_queue_index(
            self.list.len(),
            self.list_selector.scroll_position(),
            filter_active,
            &matches,
        )
    }

    fn focused_or_current_video(&self) -> Option<YoutubeMusicVideoRef> {
        if self.is_filter_active() {
            return self
                .active_focused_index()
                .and_then(|idx| self.list.get(idx).cloned());
        }
        self.list
            .get(self.list_selector.scroll_position())
            .cloned()
            .or_else(|| self.current().cloned())
    }

    fn current_or_focused_video(&self) -> Option<YoutubeMusicVideoRef> {
        self.current()
            .cloned()
            .or_else(|| self.focused_or_current_video())
    }

    fn matching_queue_indices(&self) -> Vec<usize> {
        let query = self.queue_filter.trim().to_ascii_lowercase();
        if query.is_empty() {
            return (0..self.list.len()).collect();
        }
        self.list
            .iter()
            .enumerate()
            .filter_map(|(idx, video)| {
                if video.title.to_ascii_lowercase().contains(&query)
                    || video.author.to_ascii_lowercase().contains(&query)
                    || video.album.to_ascii_lowercase().contains(&query)
                {
                    Some(idx)
                } else {
                    None
                }
            })
            .collect()
    }

    fn snap_selection_to_filter(&mut self) {
        if self.queue_filter.trim().is_empty() {
            return;
        }
        let matches = self.matching_queue_indices();
        if matches.is_empty() {
            return;
        }
        let cur = self.list_selector.scroll_position();
        if !matches.contains(&cur) {
            self.list_selector.scroll_to(matches[0]);
        }
    }

    fn step_filtered_selection(&mut self, delta: isize) {
        let matches = self.matching_queue_indices();
        if matches.is_empty() {
            return;
        }
        let cur = self.list_selector.scroll_position();
        let pos = matches.iter().position(|&idx| idx == cur).unwrap_or(0);
        let next_pos = if delta < 0 {
            pos.saturating_sub(delta.unsigned_abs())
        } else {
            pos.saturating_add(delta as usize)
                .min(matches.len().saturating_sub(1))
        };
        self.list_selector.scroll_to(matches[next_pos]);
    }

    fn retry_failed_downloads(&mut self) -> EventResponse {
        let mut musics = Vec::new();
        self.music_status
            .iter_mut()
            .for_each(|(key, music_status)| {
                if MusicDownloadStatus::DownloadFailed != *music_status {
                    return;
                }
                if let Some(e) = self.list.iter().find(|x| &x.video_id == key) {
                    musics.push(e.clone());
                    *music_status = MusicDownloadStatus::NotDownloaded;
                }
            });
        let count = musics.len();
        if count > 0 {
            DOWNLOAD_MANAGER.add_to_download_list(musics);
            ManagerMessage::Toast(format!("Retrying {count} failed download(s)")).event()
        } else {
            ManagerMessage::Toast("No failed downloads to retry".to_string()).event()
        }
    }

    fn handle_filter_key(&mut self, key: KeyEvent) -> EventResponse {
        match key.code {
            KeyCode::Esc => {
                self.queue_filter.clear();
                self.filtering_queue = false;
            }
            KeyCode::Enter => {
                self.filtering_queue = false;
                self.snap_selection_to_filter();
            }
            KeyCode::Backspace => {
                self.queue_filter.pop();
                self.snap_selection_to_filter();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.queue_filter.clear();
            }
            KeyCode::Up => self.step_filtered_selection(-1),
            KeyCode::Down => self.step_filtered_selection(1),
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.queue_filter.push(c);
                self.snap_selection_to_filter();
            }
            _ => {}
        }
        EventResponse::None
    }

    fn format_track_row(&self, index: usize, is_current: bool, is_focused: bool) -> String {
        let music_state = self
            .list
            .get(index)
            .and_then(|x| self.music_status.get(&x.video_id))
            .copied()
            .unwrap_or(MusicDownloadStatus::Downloaded);
        let indicator = music_state.indicator(
            is_current,
            !self.sink.is_paused(),
            CONFIG.player.ascii_icons,
        );
        let focus_prefix = if is_focused { "> " } else { "  " };
        if let Some(e) = self.list.get(index) {
            format!(
                "{focus_prefix}{indicator} {} | {}",
                to_bidi_string(&e.author),
                to_bidi_string(&e.title)
            )
        } else {
            String::new()
        }
    }
}

impl Screen for PlayerState {
    fn on_mouse_press(
        &mut self,
        mouse_event: crossterm::event::MouseEvent,
        frame_data: &Rect,
    ) -> EventResponse {
        let area = screen_area(*frame_data);
        if area.width == 0 || area.height == 0 {
            return EventResponse::None;
        }
        let x = mouse_event.column;
        let y = mouse_event.row;
        let [top_rect, bottom] = split_y(area, 3);
        let show_volume = should_show_volume_slider(area.width, CONFIG.player.volume_slider);
        let [list_rect, volume_rect] = if show_volume {
            split_x(top_rect, 10)
        } else {
            [top_rect, Rect::default()]
        };

        let filter_active = !self.queue_filter.trim().is_empty();
        let effective_list_rect =
            if (self.filtering_queue || filter_active) && list_rect.height >= 4 {
                split_y_start(list_rect, 1)[1]
            } else {
                list_rect
            };

        if let MouseEventKind::Down(_) = &mouse_event.kind {
            if rect_contains(&effective_list_rect, x, y, 1) {
                let (_, rel_y) = relative_pos(&effective_list_rect, x, y, 1);
                if filter_active {
                    let matches = self.matching_queue_indices();
                    let cur = self.list_selector.scroll_position();
                    let sel_pos = matches.iter().position(|&idx| idx == cur).unwrap_or(0);
                    let (start, end) = filtered_window(
                        matches.len(),
                        sel_pos,
                        effective_list_rect.height as usize,
                    );
                    if let Some(&real_idx) = matches.get(start + rel_y as usize) {
                        if start + (rel_y as usize) < end {
                            self.list_selector.scroll_to(real_idx);
                            self.activate(real_idx);
                        }
                    }
                } else if let Some(e) = self
                    .list_selector
                    .click_on(rel_y as usize, effective_list_rect.height as usize)
                {
                    self.activate(e);
                }
            }
            if rect_contains(&bottom, x, y, 1) {
                let (rel_x, _) = relative_pos(&bottom, x, y, 1);
                let size = bottom.width.saturating_sub(2) as usize;
                if size > 0 {
                    let percent = (rel_x as f64 / size as f64).clamp(0.0, 1.0);
                    if let Some(duration) = self.sink.duration() {
                        let new_position = (duration * 1000. * percent) as u64;
                        self.sink
                            .seek_to(std::time::Duration::from_millis(new_position));
                    }
                }
            }
            if show_volume && rect_contains(&volume_rect, x, y, 1) {
                let (_, rel_y) = relative_pos(&volume_rect, x, y, 1);
                let size = volume_rect.height.saturating_sub(2) as usize;
                if size > 0 {
                    let percent = (100. - rel_y as f64 / size as f64 * 100.).clamp(0.0, 100.0);
                    self.sink.set_volume(percent.round() as i32);
                }
            }
        } else if let MouseEventKind::ScrollUp = &mouse_event.kind {
            if show_volume && rect_contains(&volume_rect, x, y, 1) {
                SoundAction::Plus.apply_sound_action(self);
            } else if rect_contains(&bottom, x, y, 1) {
                SoundAction::Forward.apply_sound_action(self);
            } else if filter_active {
                self.step_filtered_selection(-1);
            } else {
                self.list_selector.scroll_up();
            }
        } else if let MouseEventKind::ScrollDown = &mouse_event.kind {
            if show_volume && rect_contains(&volume_rect, x, y, 1) {
                SoundAction::Minus.apply_sound_action(self);
            } else if rect_contains(&bottom, x, y, 1) {
                SoundAction::Backward.apply_sound_action(self);
            } else if filter_active {
                self.step_filtered_selection(1);
            } else {
                self.list_selector.scroll_down();
            }
        }
        EventResponse::None
    }

    fn on_key_press(&mut self, key: KeyEvent, frame_data: &Rect) -> EventResponse {
        if self.filtering_queue {
            return self.handle_filter_key(key);
        }

        let kb = &CONFIG.keybindings;
        let filter_active = !self.queue_filter.trim().is_empty();

        if key.code == KeyCode::Esc {
            if filter_active {
                self.queue_filter.clear();
                return EventResponse::None;
            }
            return ManagerMessage::ChangeState(self.goto).event();
        }

        if kb.matches(KeyAction::Filter, key) {
            self.filtering_queue = true;
            return EventResponse::None;
        }
        if kb.matches(KeyAction::PlayPause, key) {
            SoundAction::PlayPause.apply_sound_action(self);
            return EventResponse::None;
        }
        if kb.matches(KeyAction::Search, key) {
            return ManagerMessage::SearchFrom(Screens::MusicPlayer).event();
        }
        if kb.matches(KeyAction::Shuffle, key) {
            SoundAction::ToggleShuffle.apply_sound_action(self);
            return EventResponse::None;
        }
        if kb.matches(KeyAction::Repeat, key) {
            SoundAction::CycleRepeat.apply_sound_action(self);
            return EventResponse::None;
        }
        if kb.matches(KeyAction::Mute, key) {
            SoundAction::ToggleMute.apply_sound_action(self);
            return EventResponse::None;
        }
        if kb.matches(KeyAction::Autoplay, key) {
            SoundAction::ToggleAutoplay.apply_sound_action(self);
            return EventResponse::None;
        }
        if kb.matches(KeyAction::StartRadio, key) {
            if let Some(video) = self.focused_or_current_video() {
                api::spawn_fetch_radio(
                    video,
                    self.updater.clone(),
                    self.soundaction_sender.clone(),
                    true,
                );
                return EventResponse::None;
            }
            return ManagerMessage::Toast("No track selected for radio".to_string()).event();
        }
        if kb.matches(KeyAction::Lyrics, key) {
            if let Some(video) = self.current_or_focused_video() {
                api::spawn_fetch_lyrics(video, self.updater.clone());
                return EventResponse::None;
            }
            return ManagerMessage::Toast("No track playing".to_string()).event();
        }
        if kb.matches(KeyAction::AudioDevice, key) {
            return ManagerMessage::OpenAudioDevicePicker.event();
        }
        if kb.matches(KeyAction::Like, key) {
            if let Some(video) = self.focused_or_current_video() {
                let next = match self.liked_status.get(&video.video_id) {
                    Some(LikeStatus::Like) => LikeStatus::Indifferent,
                    _ => LikeStatus::Like,
                };
                api::spawn_rate_song(
                    video,
                    next,
                    self.updater.clone(),
                    self.soundaction_sender.clone(),
                );
                return EventResponse::None;
            }
            return ManagerMessage::Toast("No track selected".to_string()).event();
        }
        if kb.matches(KeyAction::Dislike, key) {
            if let Some(video) = self.focused_or_current_video() {
                let next = match self.liked_status.get(&video.video_id) {
                    Some(LikeStatus::Dislike) => LikeStatus::Indifferent,
                    _ => LikeStatus::Dislike,
                };
                api::spawn_rate_song(
                    video,
                    next,
                    self.updater.clone(),
                    self.soundaction_sender.clone(),
                );
                return EventResponse::None;
            }
            return ManagerMessage::Toast("No track selected".to_string()).event();
        }
        if kb.matches(KeyAction::AddToPlaylist, key) {
            if let Some(video) = self.focused_or_current_video() {
                return ManagerMessage::OpenAddToPlaylist(video).event();
            }
            return ManagerMessage::Toast("No track selected".to_string()).event();
        }
        if kb.matches(KeyAction::RemoveFromQueue, key) {
            if self.active_focused_index().is_some() {
                SoundAction::RemoveFromQueue.apply_sound_action(self);
                self.snap_selection_to_filter();
            }
            return EventResponse::None;
        }
        if kb.matches(KeyAction::DeleteFromCache, key) {
            if let Some(video) = self.focused_or_current_video() {
                return ManagerMessage::OpenConfirmDeleteCache(video).event();
            }
            return ManagerMessage::Toast("No track selected".to_string()).event();
        }
        if kb.matches(KeyAction::ClearQueue, key) {
            self.queue_filter.clear();
            SoundAction::Cleanup.apply_sound_action(self);
            return EventResponse::None;
        }
        if kb.matches(KeyAction::RetryFailed, key) {
            return self.retry_failed_downloads();
        }
        if kb.matches(KeyAction::VolumeUp, key) {
            SoundAction::Plus.apply_sound_action(self);
            return EventResponse::None;
        }
        if kb.matches(KeyAction::VolumeDown, key) {
            SoundAction::Minus.apply_sound_action(self);
            return EventResponse::None;
        }
        if kb.matches(KeyAction::MoveUp, key) {
            if self.active_focused_index().is_some() {
                SoundAction::MoveQueueItem(-1).apply_sound_action(self);
            }
            return EventResponse::None;
        }
        if kb.matches(KeyAction::MoveDown, key) {
            if self.active_focused_index().is_some() {
                SoundAction::MoveQueueItem(1).apply_sound_action(self);
            }
            return EventResponse::None;
        }

        let page_step = screen_area(*frame_data).height.saturating_sub(6).max(1) as usize;
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                if filter_active {
                    self.step_filtered_selection(-1);
                } else {
                    self.list_selector.scroll_up();
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if filter_active {
                    self.step_filtered_selection(1);
                } else {
                    self.list_selector.scroll_down();
                }
            }
            KeyCode::PageUp => {
                if filter_active {
                    self.step_filtered_selection(-(page_step as isize));
                } else {
                    self.list_selector.page_up(page_step);
                }
            }
            KeyCode::PageDown => {
                if filter_active {
                    self.step_filtered_selection(page_step as isize);
                } else {
                    self.list_selector.page_down(page_step);
                }
            }
            KeyCode::Home | KeyCode::Char('g') => {
                if filter_active {
                    if let Some(&first) = self.matching_queue_indices().first() {
                        self.list_selector.scroll_to(first);
                    }
                } else {
                    self.list_selector.scroll_home();
                }
            }
            KeyCode::End | KeyCode::Char('G') => {
                if filter_active {
                    if let Some(&last) = self.matching_queue_indices().last() {
                        self.list_selector.scroll_to(last);
                    }
                } else {
                    self.list_selector.scroll_end();
                }
            }
            KeyCode::Enter => {
                if self.active_focused_index().is_some() {
                    if let Some(e) = self.list_selector.play() {
                        self.activate(e);
                    }
                }
            }
            KeyCode::Char('<') | KeyCode::Left | KeyCode::Char('h') => {
                if key.modifiers.contains(KeyModifiers::CONTROL) {
                    SoundAction::Previous(1).apply_sound_action(self);
                } else {
                    SoundAction::Backward.apply_sound_action(self);
                }
            }
            KeyCode::Char('>') | KeyCode::Right | KeyCode::Char('l') => {
                if key.modifiers.contains(KeyModifiers::CONTROL) {
                    SoundAction::Next(1).apply_sound_action(self);
                } else {
                    SoundAction::Forward.apply_sound_action(self);
                }
            }
            _ => {}
        }
        EventResponse::None
    }

    fn render(&mut self, f: &mut ratatui::Frame) {
        let area = screen_area(f.size());
        if area.width == 0 || area.height == 0 {
            return;
        }
        let resolved = CONFIG.player.resolved_styles();
        let show_volume = should_show_volume_slider(area.width, CONFIG.player.volume_slider);
        let [top_rect, progress_rect] = split_y(area, 3);
        let [list_rect, volume_rect] = if show_volume {
            split_x(top_rect, 10)
        } else {
            [top_rect, Rect::default()]
        };

        let gauge_colors = if self.sink.is_finished() || self.current().is_none() {
            AppStatus::NoMusic
        } else if self.sink.is_paused() {
            AppStatus::Paused
        } else {
            AppStatus::Playing
        }
        .style();

        if show_volume {
            let mut gauge = VerticalGauge::default()
                .block(
                    Block::default()
                        .title(" Volume ")
                        .borders(Borders::ALL)
                        .border_style(resolved.text_next),
                )
                .gauge_style(if self.sink.is_muted() {
                    resolved.gauge_paused
                } else {
                    gauge_colors
                });
            if self.sink.is_muted() {
                gauge = gauge.ratio(0.0).label("MUTE");
            } else {
                gauge = gauge.ratio((self.sink.volume() as f64 / 100.0).clamp(0.0, 1.0));
            }
            f.render_widget(gauge, volume_rect);
        }

        let current_time = self.sink.elapsed().as_secs();
        let total_time = self.sink.duration().map(|x| x as u32).unwrap_or(0);
        let current_track_bidi = self.current().map(|x| to_bidi_string(&x.to_string()));
        let current_like = self
            .current()
            .and_then(|v| self.liked_status.get(&v.video_id).copied());
        let raw_title = format_progress_title(
            self.is_buffering_current(),
            self.sink.is_paused(),
            self.sink.is_finished() || self.current().is_none(),
            self.shuffle_enabled,
            self.repeat_mode,
            self.autoplay_enabled,
            current_like,
            self.sink.is_muted(),
            self.sink.volume_percent(),
            show_volume,
            CONFIG.player.ascii_icons,
            current_track_bidi.as_deref(),
        );
        let progress_title =
            truncate_ellipsis(&raw_title, progress_rect.width.saturating_sub(2) as usize);

        let ratio = if self.sink.is_finished() {
            0.0
        } else {
            let p = self.sink.percentage();
            if p.is_finite() {
                p.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };

        f.render_widget(
            Gauge::default()
                .block(
                    Block::default()
                        .title(progress_title)
                        .borders(Borders::ALL)
                        .border_style(resolved.text_next),
                )
                .gauge_style(gauge_colors)
                .ratio(ratio)
                .label(format!(
                    "{}:{:02} / {}:{:02}",
                    current_time / 60,
                    current_time % 60,
                    total_time / 60,
                    total_time % 60
                )),
            progress_rect,
        );

        self.list_selector.update(self.list.len(), self.current);

        let filter_active = !self.queue_filter.trim().is_empty();
        let show_filter_bar = (self.filtering_queue || filter_active) && list_rect.height >= 4;
        let actual_list_rect = if show_filter_bar {
            let [filter_rect, remaining_rect] = split_y_start(list_rect, 1);
            let match_count = if filter_active {
                self.matching_queue_indices().len()
            } else {
                self.list.len()
            };
            let prompt = if self.filtering_queue {
                format!(
                    " Filter: {}_  ({match_count}/{})  [Enter] Done  [Esc] Clear",
                    self.queue_filter,
                    self.list.len()
                )
            } else {
                format!(
                    " Filter: {}  ({match_count}/{})  [/] Edit  [Esc] Clear",
                    self.queue_filter,
                    self.list.len()
                )
            };
            f.render_widget(
                Paragraph::new(truncate_ellipsis(&prompt, filter_rect.width as usize))
                    .style(resolved.text_searching),
                filter_rect,
            );
            remaining_rect
        } else {
            list_rect
        };

        let base_title = match &self.playlist_name {
            Some(name) if !name.is_empty() => format!(" {} ", to_bidi_string(name)),
            _ => " Playlist ".to_string(),
        };

        if filter_active {
            let matches = self.matching_queue_indices();
            let title = format!("{}({}/{}) ", base_title, matches.len(), self.list.len());
            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(resolved.text_next)
                .title(truncate_ellipsis(
                    &title,
                    actual_list_rect.width.saturating_sub(2) as usize,
                ));

            if matches.is_empty() {
                f.render_widget(
                    Paragraph::new(format!("  No tracks matching '{}'", self.queue_filter))
                        .block(block)
                        .style(resolved.text_waiting),
                    actual_list_rect,
                );
            } else {
                let focused = self.list_selector.scroll_position();
                let sel_pos = matches.iter().position(|&idx| idx == focused).unwrap_or(0);
                let (start, end) =
                    filtered_window(matches.len(), sel_pos, actual_list_rect.height as usize);
                let items: Vec<ListItem> = matches[start..end]
                    .iter()
                    .map(|&real_idx| {
                        let is_current = real_idx == self.current;
                        let is_focused = real_idx == focused;
                        let music_state = self
                            .list
                            .get(real_idx)
                            .and_then(|x| self.music_status.get(&x.video_id))
                            .copied()
                            .unwrap_or(MusicDownloadStatus::Downloaded);
                        let style = if is_current {
                            music_state.style(Some(!self.sink.is_paused()))
                        } else if is_focused {
                            invert(music_state.style(None))
                        } else {
                            music_state.style(None)
                        };
                        let text = self.format_track_row(real_idx, is_current, is_focused);
                        ListItem::new(text).style(style)
                    })
                    .collect();
                f.render_widget(List::new(items).block(block), actual_list_rect);
            }
        } else {
            let list_title = truncate_ellipsis(
                &base_title,
                actual_list_rect.width.saturating_sub(2) as usize,
            );
            self.list_selector.render(
                actual_list_rect,
                f.buffer_mut(),
                |index, is_current, is_focused| {
                    let music_state = self
                        .list
                        .get(index)
                        .and_then(|x| self.music_status.get(&x.video_id))
                        .copied()
                        .unwrap_or(MusicDownloadStatus::Downloaded);
                    let style = if is_current {
                        music_state.style(Some(!self.sink.is_paused()))
                    } else if is_focused {
                        invert(music_state.style(None))
                    } else {
                        music_state.style(None)
                    };
                    (style, self.format_track_row(index, is_current, is_focused))
                },
                &list_title,
            );
        }
    }

    fn handle_global_message(&mut self, message: ManagerMessage) -> EventResponse {
        match message {
            ManagerMessage::RestartPlayer => {
                SoundAction::RestartPlayer.apply_sound_action(self);
                ManagerMessage::ChangeState(Screens::MusicPlayer).event()
            }
            _ => EventResponse::None,
        }
    }

    fn close(&mut self, _: Screens) -> EventResponse {
        self.filtering_queue = false;
        EventResponse::None
    }

    fn open(&mut self) -> EventResponse {
        EventResponse::None
    }

    fn is_text_input_active(&self) -> bool {
        self.filtering_queue
    }

    fn footer_hints(&self) -> String {
        if self.filtering_queue {
            return "[Enter] Apply filter  [Up/Down] Select  [Ctrl+U] Clear  [Esc] Cancel"
                .to_string();
        }
        let kb = &CONFIG.keybindings;
        format!(
            "[{}] Play/Pause  [{}] Search  [{}] Shuffle  [{}] Repeat  [{}] Mute  [{}] Lyrics  [{}] Device  [{}] Help  [{}] Quit",
            kb.label(KeyAction::PlayPause),
            kb.label(KeyAction::Search),
            kb.label(KeyAction::Shuffle),
            kb.label(KeyAction::Repeat),
            kb.label(KeyAction::Mute),
            kb.label(KeyAction::Lyrics),
            kb.label(KeyAction::AudioDevice),
            kb.label(KeyAction::Help),
            kb.label(KeyAction::Quit),
        )
    }
}

#[cfg(test)]
mod tests {
    use common_structs::RepeatMode;
    use ytpapi2::LikeStatus;

    use super::{
        format_progress_title, resolve_focused_queue_index, should_show_volume_slider,
        MIN_VOLUME_SLIDER_WIDTH,
    };

    #[test]
    fn volume_slider_auto_hides_on_narrow_terminals() {
        assert!(!should_show_volume_slider(
            MIN_VOLUME_SLIDER_WIDTH - 1,
            true
        ));
        assert!(should_show_volume_slider(MIN_VOLUME_SLIDER_WIDTH, true));
        assert!(should_show_volume_slider(120, true));
        assert!(!should_show_volume_slider(120, false));
        assert!(!should_show_volume_slider(0, true));
    }

    #[test]
    fn progress_title_includes_non_color_state_and_mode_badges() {
        let playing = format_progress_title(
            false,
            false,
            false,
            true,
            RepeatMode::All,
            true,
            Some(LikeStatus::Like),
            false,
            75,
            false,
            false,
            Some("Artist | Song"),
        );
        assert!(playing.contains("[PLAYING]"));
        assert!(playing.contains("[SHUF]"));
        assert!(playing.contains("[RPT:ALL]"));
        assert!(playing.contains("[AUTO]"));
        assert!(playing.contains("[♥]"));
        assert!(playing.contains("Vol: 75%"));
        assert!(playing.contains("Artist | Song"));

        let muted_ascii = format_progress_title(
            false,
            true,
            false,
            false,
            RepeatMode::One,
            false,
            Some(LikeStatus::Like),
            true,
            40,
            true,
            true,
            Some("Track"),
        );
        assert!(muted_ascii.contains("[PAUSED]"));
        assert!(muted_ascii.contains("[RPT:1]"));
        assert!(muted_ascii.contains("[+]"));
        assert!(muted_ascii.contains("[MUTE]"));
        assert!(!muted_ascii.contains("Vol: 40%"));

        // Paused + stopped/empty queue must display [STOPPED], not [PAUSED].
        let paused_and_stopped = format_progress_title(
            false,
            true,
            true,
            false,
            RepeatMode::Off,
            false,
            None,
            false,
            50,
            true,
            false,
            None,
        );
        assert!(paused_and_stopped.contains("[STOPPED]"));
        assert!(!paused_and_stopped.contains("[PAUSED]"));

        let buffering = format_progress_title(
            true,
            false,
            true,
            false,
            RepeatMode::Off,
            false,
            None,
            false,
            50,
            true,
            false,
            None,
        );
        assert!(buffering.contains("[BUFFERING]"));
        assert!(buffering.contains("No music playing"));
    }

    #[test]
    fn resolve_focused_queue_index_blocks_hidden_unmatched_tracks() {
        assert_eq!(resolve_focused_queue_index(0, 0, false, &[]), None);
        assert_eq!(resolve_focused_queue_index(3, 3, false, &[]), None);
        assert_eq!(resolve_focused_queue_index(3, 1, false, &[]), Some(1));

        // Filter active with 0 matches must return None even when scroll_position is in range.
        assert_eq!(resolve_focused_queue_index(3, 0, true, &[]), None);
        // Filter active with cursor on a non-matching index must return None.
        assert_eq!(resolve_focused_queue_index(3, 0, true, &[1, 2]), None);
        // Filter active with cursor on a matching index returns Some(idx).
        assert_eq!(resolve_focused_queue_index(3, 2, true, &[1, 2]), Some(2));
    }
}
