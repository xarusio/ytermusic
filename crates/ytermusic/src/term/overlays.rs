//! Modal overlays (help, lyrics, audio device picker, playlist picker, confirmations).

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::{Alignment, Rect},
    style::Modifier,
    text::Line,
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap},
    Frame,
};
use ytpapi2::{YoutubeMusicPlaylistRef, YoutubeMusicVideoRef};

use crate::{
    config::KeyAction,
    consts::CONFIG,
    structures::sound_action::SoundAction,
    utils::{invert, to_bidi_string, truncate_ellipsis},
};

/// Result produced when an overlay handles an input event.
#[derive(Debug, Clone)]
pub enum OverlayAction {
    /// Keep the overlay open; the input was consumed.
    None,
    /// Close the overlay without further action.
    Close,
    /// Dispatch a [`SoundAction`] and close the overlay.
    SendSoundAction(SoundAction),
    /// Add `video` to `playlist` via the YouTube Music API and close the overlay.
    AddToPlaylist {
        playlist: YoutubeMusicPlaylistRef,
        video: YoutubeMusicVideoRef,
    },
}

/// Centered, on-demand modal popups rendered over the active screen.
#[derive(Debug, Clone)]
pub enum Overlay {
    Help {
        scroll: u16,
    },
    Lyrics {
        title: String,
        author: String,
        loading: bool,
        text: Option<String>,
        source: Option<String>,
        error: Option<String>,
        scroll: u16,
    },
    AudioDevices {
        devices: Vec<Option<String>>,
        selected: usize,
    },
    AddToPlaylist {
        video: YoutubeMusicVideoRef,
        playlists: Vec<YoutubeMusicPlaylistRef>,
        selected: usize,
    },
    ConfirmDeleteCache {
        video: YoutubeMusicVideoRef,
    },
}

/// Computes a centered rectangle within `area`, capped cleanly to terminal bounds.
/// Never panics even on `0x0` or tiny terminals (e.g. `20x8`).
pub fn centered_rect(area: Rect, max_width: u16, max_height: u16) -> Rect {
    if area.width == 0 || area.height == 0 {
        return area;
    }
    let avail_w = if area.width > 4 {
        area.width - 2
    } else {
        area.width
    };
    let avail_h = if area.height > 4 {
        area.height - 2
    } else {
        area.height
    };
    let width = max_width.max(1).min(avail_w);
    let height = max_height.max(1).min(avail_h);
    let x = area.x + (area.width - width) / 2;
    let y = area.y + (area.height - height) / 2;
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn help_lines() -> Vec<String> {
    let kb = &CONFIG.keybindings;
    vec![
        "PLAYBACK".to_string(),
        format!(
            "  {:<18} Play / Pause",
            format!("[{}]", kb.label(KeyAction::PlayPause))
        ),
        "  [Left / Right]     Seek -5s / +5s (or h / l, < / >)".to_string(),
        "  [Ctrl+Left/Right]  Previous / Next track (or Ctrl+h / Ctrl+l)".to_string(),
        format!(
            "  {:<18} Volume Up / Down (also =)",
            format!(
                "[{} / {}]",
                kb.label(KeyAction::VolumeUp),
                kb.label(KeyAction::VolumeDown)
            )
        ),
        format!(
            "  {:<18} Toggle Mute",
            format!("[{}]", kb.label(KeyAction::Mute))
        ),
        format!(
            "  {:<18} Toggle Shuffle (non-destructive)",
            format!("[{}]", kb.label(KeyAction::Shuffle))
        ),
        format!(
            "  {:<18} Cycle Repeat (Off / All / One)",
            format!("[{}]", kb.label(KeyAction::Repeat))
        ),
        format!(
            "  {:<18} Toggle Autoplay Radio",
            format!("[{}]", kb.label(KeyAction::Autoplay))
        ),
        format!(
            "  {:<18} Start Radio from track",
            format!("[{}]", kb.label(KeyAction::StartRadio))
        ),
        format!(
            "  {:<18} Switch Audio Output Device",
            format!("[{}]", kb.label(KeyAction::AudioDevice))
        ),
        String::new(),
        "QUEUE & INTERACTIONS".to_string(),
        format!(
            "  {:<18} Open Search",
            format!("[{}]", kb.label(KeyAction::Search))
        ),
        format!(
            "  {:<18} Filter current list",
            format!("[{}]", kb.label(KeyAction::Filter))
        ),
        format!(
            "  {:<18} Move queue track Up / Down (or Shift+Up/Down)",
            format!(
                "[{} / {}]",
                kb.label(KeyAction::MoveUp),
                kb.label(KeyAction::MoveDown)
            )
        ),
        format!(
            "  {:<18} Remove from queue (keeps cache, also Del)",
            format!("[{}]", kb.label(KeyAction::RemoveFromQueue))
        ),
        format!(
            "  {:<18} Delete cached audio file from disk",
            format!("[{}]", kb.label(KeyAction::DeleteFromCache))
        ),
        format!(
            "  {:<18} Clear queue",
            format!("[{}]", kb.label(KeyAction::ClearQueue))
        ),
        format!(
            "  {:<18} Retry failed downloads",
            format!("[{}]", kb.label(KeyAction::RetryFailed))
        ),
        format!(
            "  {:<18} View Lyrics for current track",
            format!("[{}]", kb.label(KeyAction::Lyrics))
        ),
        format!(
            "  {:<18} Like / Dislike track",
            format!(
                "[{} / {}]",
                kb.label(KeyAction::Like),
                kb.label(KeyAction::Dislike)
            )
        ),
        format!(
            "  {:<18} Add track to YouTube Music playlist",
            format!("[{}]", kb.label(KeyAction::AddToPlaylist))
        ),
        String::new(),
        "PLAYLISTS & NAVIGATION".to_string(),
        format!(
            "  {:<18} Pin / Unpin playlist for offline cache",
            format!("[{}]", kb.label(KeyAction::PinPlaylist))
        ),
        format!(
            "  {:<18} Inspect playlist tracks",
            format!("[{}]", kb.label(KeyAction::InspectPlaylist))
        ),
        format!(
            "  {:<18} Queue track next / append to queue",
            format!(
                "[{} / {}]",
                kb.label(KeyAction::QueueNext),
                kb.label(KeyAction::QueueAppend)
            )
        ),
        "  [Up/Down, k/j]     Move selection".to_string(),
        "  [PgUp / PgDn]      Page Up / Down".to_string(),
        "  [Home/End, g/G]    Jump to Top / Bottom".to_string(),
        "  [Esc]              Back / Clear filter / Close popup".to_string(),
        format!(
            "  {:<18} Toggle this Help popup",
            format!("[{}]", kb.label(KeyAction::Help))
        ),
        format!(
            "  {:<18} Quit (also Ctrl+C)",
            format!("[{}]", kb.label(KeyAction::Quit))
        ),
    ]
}

fn lyrics_line_count(text: Option<&str>, source: Option<&str>) -> u16 {
    let body = text.map(|t| t.lines().count()).unwrap_or(1);
    let extra = if source.is_some() { 2 } else { 0 };
    (body + extra).min(u16::MAX as usize) as u16
}

pub(crate) fn format_lyrics_content(body: &str, source: Option<&str>) -> String {
    let mut content = body
        .lines()
        .map(to_bidi_string)
        .collect::<Vec<_>>()
        .join("\n");
    if let Some(src) = source {
        if !src.trim().is_empty() {
            content.push_str("\n\n");
            content.push_str(
                &src.lines()
                    .map(to_bidi_string)
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
    }
    content
}

fn window_range(total: usize, selected: usize, visible_rows: usize) -> (usize, usize) {
    if total == 0 || visible_rows == 0 {
        return (0, 0);
    }
    let clamped_sel = selected.min(total - 1);
    let start = if clamped_sel >= visible_rows {
        clamped_sel + 1 - visible_rows
    } else {
        0
    };
    let end = (start + visible_rows).min(total);
    (start, end)
}

impl Overlay {
    /// Handles a key event while this overlay is active.
    pub fn on_key_press(&mut self, key: KeyEvent) -> OverlayAction {
        match self {
            Overlay::Help { scroll } => {
                if key.code == KeyCode::Esc
                    || key.code == KeyCode::Char('q')
                    || CONFIG.keybindings.matches(KeyAction::Help, key)
                {
                    return OverlayAction::Close;
                }
                let max_scroll = help_lines().len().saturating_sub(1) as u16;
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => {
                        *scroll = scroll.saturating_add(1).min(max_scroll);
                    }
                    KeyCode::PageUp => *scroll = scroll.saturating_sub(8),
                    KeyCode::PageDown => *scroll = scroll.saturating_add(8).min(max_scroll),
                    KeyCode::Home | KeyCode::Char('g') => *scroll = 0,
                    KeyCode::End | KeyCode::Char('G') => *scroll = max_scroll,
                    _ => {}
                }
                OverlayAction::None
            }
            Overlay::Lyrics {
                text,
                source,
                scroll,
                ..
            } => {
                if key.code == KeyCode::Esc
                    || key.code == KeyCode::Char('q')
                    || CONFIG.keybindings.matches(KeyAction::Lyrics, key)
                {
                    return OverlayAction::Close;
                }
                let max_scroll =
                    lyrics_line_count(text.as_deref(), source.as_deref()).saturating_sub(1);
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => {
                        *scroll = scroll.saturating_add(1).min(max_scroll);
                    }
                    KeyCode::PageUp => *scroll = scroll.saturating_sub(10),
                    KeyCode::PageDown => *scroll = scroll.saturating_add(10).min(max_scroll),
                    KeyCode::Home | KeyCode::Char('g') => *scroll = 0,
                    KeyCode::End | KeyCode::Char('G') => *scroll = max_scroll,
                    _ => {}
                }
                OverlayAction::None
            }
            Overlay::AudioDevices { devices, selected } => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => OverlayAction::Close,
                KeyCode::Up | KeyCode::Char('k') => {
                    *selected = selected.saturating_sub(1);
                    OverlayAction::None
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if !devices.is_empty() {
                        *selected = (*selected + 1).min(devices.len() - 1);
                    }
                    OverlayAction::None
                }
                KeyCode::PageUp => {
                    *selected = selected.saturating_sub(5);
                    OverlayAction::None
                }
                KeyCode::PageDown => {
                    if !devices.is_empty() {
                        *selected = (*selected + 5).min(devices.len() - 1);
                    }
                    OverlayAction::None
                }
                KeyCode::Home | KeyCode::Char('g') => {
                    *selected = 0;
                    OverlayAction::None
                }
                KeyCode::End | KeyCode::Char('G') => {
                    if !devices.is_empty() {
                        *selected = devices.len() - 1;
                    }
                    OverlayAction::None
                }
                KeyCode::Enter => {
                    if let Some(choice) = devices.get(*selected).cloned() {
                        OverlayAction::SendSoundAction(SoundAction::SwitchAudioDevice(choice))
                    } else {
                        OverlayAction::Close
                    }
                }
                _ => OverlayAction::None,
            },
            Overlay::AddToPlaylist {
                video,
                playlists,
                selected,
            } => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => OverlayAction::Close,
                KeyCode::Up | KeyCode::Char('k') => {
                    *selected = selected.saturating_sub(1);
                    OverlayAction::None
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if !playlists.is_empty() {
                        *selected = (*selected + 1).min(playlists.len() - 1);
                    }
                    OverlayAction::None
                }
                KeyCode::PageUp => {
                    *selected = selected.saturating_sub(5);
                    OverlayAction::None
                }
                KeyCode::PageDown => {
                    if !playlists.is_empty() {
                        *selected = (*selected + 5).min(playlists.len() - 1);
                    }
                    OverlayAction::None
                }
                KeyCode::Home | KeyCode::Char('g') => {
                    *selected = 0;
                    OverlayAction::None
                }
                KeyCode::End | KeyCode::Char('G') => {
                    if !playlists.is_empty() {
                        *selected = playlists.len() - 1;
                    }
                    OverlayAction::None
                }
                KeyCode::Enter => {
                    if let Some(playlist) = playlists.get(*selected).cloned() {
                        OverlayAction::AddToPlaylist {
                            playlist,
                            video: video.clone(),
                        }
                    } else {
                        OverlayAction::Close
                    }
                }
                _ => OverlayAction::None,
            },
            Overlay::ConfirmDeleteCache { video } => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => {
                    OverlayAction::SendSoundAction(SoundAction::DeleteFromCache(video.clone()))
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc | KeyCode::Char('q') => {
                    OverlayAction::Close
                }
                _ => OverlayAction::None,
            },
        }
    }

    /// Handles mouse wheel scrolling while an overlay is open.
    pub fn on_mouse_scroll(&mut self, up: bool) {
        match self {
            Overlay::Help { scroll } => {
                let max_scroll = help_lines().len().saturating_sub(1) as u16;
                if up {
                    *scroll = scroll.saturating_sub(1);
                } else {
                    *scroll = scroll.saturating_add(1).min(max_scroll);
                }
            }
            Overlay::Lyrics {
                text,
                source,
                scroll,
                ..
            } => {
                let max_scroll =
                    lyrics_line_count(text.as_deref(), source.as_deref()).saturating_sub(1);
                if up {
                    *scroll = scroll.saturating_sub(1);
                } else {
                    *scroll = scroll.saturating_add(1).min(max_scroll);
                }
            }
            Overlay::AudioDevices { devices, selected } => {
                if up {
                    *selected = selected.saturating_sub(1);
                } else if !devices.is_empty() {
                    *selected = (*selected + 1).min(devices.len() - 1);
                }
            }
            Overlay::AddToPlaylist {
                playlists,
                selected,
                ..
            } => {
                if up {
                    *selected = selected.saturating_sub(1);
                } else if !playlists.is_empty() {
                    *selected = (*selected + 1).min(playlists.len() - 1);
                }
            }
            Overlay::ConfirmDeleteCache { .. } => {}
        }
    }

    /// Renders this overlay centered over the current terminal frame.
    pub fn render(&self, frame: &mut Frame, active_device: Option<&str>) {
        let total = frame.size();
        if total.width < 3 || total.height < 3 {
            return;
        }
        let resolved = CONFIG.player.resolved_styles();

        match self {
            Overlay::Help { scroll } => {
                let popup = centered_rect(total, 76, 30);
                frame.render_widget(Clear, popup);

                let block = Block::default()
                    .borders(Borders::ALL)
                    .border_style(resolved.modal_border)
                    .title(truncate_ellipsis(
                        " Keybindings Help (Up/Down Scroll, Esc/? Close) ",
                        popup.width.saturating_sub(2) as usize,
                    ));
                let lines: Vec<Line> = help_lines()
                    .into_iter()
                    .map(|l| {
                        if !l.starts_with(' ') && !l.is_empty() {
                            Line::styled(l, resolved.text_next.add_modifier(Modifier::BOLD))
                        } else {
                            Line::styled(l, resolved.text_next)
                        }
                    })
                    .collect();

                let inner_h = popup.height.saturating_sub(2);
                let max_scroll = lines.len().saturating_sub(inner_h as usize) as u16;
                let clamped_scroll = (*scroll).min(max_scroll);

                frame.render_widget(
                    Paragraph::new(lines)
                        .block(block)
                        .style(resolved.text_next)
                        .wrap(Wrap { trim: false })
                        .scroll((clamped_scroll, 0)),
                    popup,
                );
            }
            Overlay::Lyrics {
                title,
                author,
                loading,
                text,
                source,
                error,
                scroll,
            } => {
                let popup = centered_rect(total, 76, 30);
                frame.render_widget(Clear, popup);

                let header = format!(
                    " Lyrics: {} - {} (Esc/y Close) ",
                    to_bidi_string(author),
                    to_bidi_string(title)
                );
                let block = Block::default()
                    .borders(Borders::ALL)
                    .border_style(resolved.modal_border)
                    .title(truncate_ellipsis(
                        &header,
                        popup.width.saturating_sub(2) as usize,
                    ));

                if *loading {
                    frame.render_widget(
                        Paragraph::new("\nLoading lyrics...")
                            .block(block)
                            .style(resolved.text_searching)
                            .alignment(Alignment::Center)
                            .wrap(Wrap { trim: false }),
                        popup,
                    );
                } else if let Some(err) = error {
                    frame.render_widget(
                        Paragraph::new(format!("\nFailed to load lyrics:\n{err}"))
                            .block(block)
                            .style(resolved.text_error)
                            .alignment(Alignment::Center)
                            .wrap(Wrap { trim: false }),
                        popup,
                    );
                } else if let Some(body) = text {
                    let content = format_lyrics_content(body, source.as_deref());
                    let line_count = content.lines().count();
                    let inner_h = popup.height.saturating_sub(2) as usize;
                    let max_scroll = line_count.saturating_sub(inner_h) as u16;
                    let clamped_scroll = (*scroll).min(max_scroll);

                    frame.render_widget(
                        Paragraph::new(content)
                            .block(block)
                            .style(resolved.text_next)
                            .wrap(Wrap { trim: false })
                            .scroll((clamped_scroll, 0)),
                        popup,
                    );
                } else {
                    frame.render_widget(
                        Paragraph::new("\nNo lyrics available for this track.")
                            .block(block)
                            .style(resolved.text_waiting)
                            .alignment(Alignment::Center)
                            .wrap(Wrap { trim: false }),
                        popup,
                    );
                }
            }
            Overlay::AudioDevices { devices, selected } => {
                let desired_h = (devices.len() as u16).saturating_add(4).clamp(6, 20);
                let popup = centered_rect(total, 66, desired_h);
                frame.render_widget(Clear, popup);

                let block = Block::default()
                    .borders(Borders::ALL)
                    .border_style(resolved.modal_border)
                    .title(truncate_ellipsis(
                        " Audio Output Device (Enter Select, Esc Cancel) ",
                        popup.width.saturating_sub(2) as usize,
                    ));

                let inner_h = popup.height.saturating_sub(2) as usize;
                let inner_w = popup.width.saturating_sub(2) as usize;
                let (start, end) = window_range(devices.len(), *selected, inner_h);

                let items: Vec<ListItem> = (start..end)
                    .map(|idx| {
                        let dev = &devices[idx];
                        let name = dev.as_deref().unwrap_or("System Default");
                        let is_active = dev.as_deref() == active_device;
                        let is_selected = idx == *selected;
                        let prefix = if is_selected { "> " } else { "  " };
                        let suffix = if is_active { " [active]" } else { "" };
                        let row = truncate_ellipsis(&format!("{prefix}{name}{suffix}"), inner_w);
                        let style = if is_selected {
                            invert(resolved.text_next)
                        } else if is_active {
                            resolved.text_playing
                        } else {
                            resolved.text_next
                        };
                        ListItem::new(row).style(style)
                    })
                    .collect();

                frame.render_widget(List::new(items).block(block), popup);
            }
            Overlay::AddToPlaylist {
                video,
                playlists,
                selected,
            } => {
                let desired_h = (playlists.len() as u16).saturating_add(5).clamp(7, 22);
                let popup = centered_rect(total, 68, desired_h);
                frame.render_widget(Clear, popup);

                let title = format!(
                    " Add '{}' to Playlist (Enter Add, Esc Cancel) ",
                    to_bidi_string(&video.title)
                );
                let block = Block::default()
                    .borders(Borders::ALL)
                    .border_style(resolved.modal_border)
                    .title(truncate_ellipsis(
                        &title,
                        popup.width.saturating_sub(2) as usize,
                    ));

                if playlists.is_empty() {
                    frame.render_widget(
                        Paragraph::new(
                            "\nNo editable YouTube Music playlists available.\nWait for your library to load or sign in, then try again.\n\n[Esc] Close",
                        )
                        .block(block)
                        .style(resolved.text_next)
                        .alignment(Alignment::Center)
                        .wrap(Wrap { trim: false }),
                        popup,
                    );
                    return;
                }

                let inner_h = popup.height.saturating_sub(2) as usize;
                let inner_w = popup.width.saturating_sub(2) as usize;
                let (start, end) = window_range(playlists.len(), *selected, inner_h);

                let items: Vec<ListItem> = (start..end)
                    .map(|idx| {
                        let pl = &playlists[idx];
                        let is_selected = idx == *selected;
                        let prefix = if is_selected { "> " } else { "  " };
                        let label = if pl.subtitle.is_empty() {
                            format!("{prefix}{}", to_bidi_string(&pl.name))
                        } else {
                            format!(
                                "{prefix}{} ({})",
                                to_bidi_string(&pl.name),
                                to_bidi_string(&pl.subtitle)
                            )
                        };
                        let style = if is_selected {
                            invert(resolved.text_next)
                        } else {
                            resolved.text_next
                        };
                        ListItem::new(truncate_ellipsis(&label, inner_w)).style(style)
                    })
                    .collect();

                frame.render_widget(List::new(items).block(block), popup);
            }
            Overlay::ConfirmDeleteCache { video } => {
                let popup = centered_rect(total, 60, 9);
                frame.render_widget(Clear, popup);

                let block = Block::default()
                    .borders(Borders::ALL)
                    .border_style(resolved.modal_border)
                    .title(truncate_ellipsis(
                        " Confirm Delete Cache ",
                        popup.width.saturating_sub(2) as usize,
                    ));

                let body = format!(
                    "Delete cached audio file from disk?\n{} - {}\n\n[y] Delete   [n / Esc] Cancel",
                    to_bidi_string(&video.author),
                    to_bidi_string(&video.title)
                );

                frame.render_widget(
                    Paragraph::new(body)
                        .block(block)
                        .style(resolved.text_next)
                        .alignment(Alignment::Center)
                        .wrap(Wrap { trim: false }),
                    popup,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{backend::TestBackend, layout::Rect, Terminal};
    use ytpapi2::{YoutubeMusicPlaylistRef, YoutubeMusicVideoRef};

    use super::{centered_rect, Overlay, OverlayAction};
    use crate::structures::sound_action::SoundAction;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn sample_video() -> YoutubeMusicVideoRef {
        YoutubeMusicVideoRef {
            title: "Bohemian Rhapsody".to_string(),
            author: "Queen".to_string(),
            album: "A Night at the Opera".to_string(),
            video_id: "fJ9rUzIMcZQ".to_string(),
            duration: "5:55".to_string(),
        }
    }

    fn sample_playlist(name: &str, id: &str) -> YoutubeMusicPlaylistRef {
        YoutubeMusicPlaylistRef {
            name: name.to_string(),
            subtitle: "Playlist".to_string(),
            browse_id: id.to_string(),
        }
    }

    #[test]
    fn centered_rect_bounds_for_tiny_and_normal_terminals() {
        for (w, h) in [(0, 0), (1, 1), (4, 3), (20, 8), (80, 24), (160, 50)] {
            let area = Rect::new(0, 0, w, h);
            let r = centered_rect(area, 76, 30);
            assert!(r.x >= area.x);
            assert!(r.y >= area.y);
            assert!(r.x + r.width <= area.x + area.width);
            assert!(r.y + r.height <= area.y + area.height);
        }

        let tiny = centered_rect(Rect::new(0, 0, 20, 8), 76, 30);
        assert_eq!(tiny, Rect::new(1, 1, 18, 6));
    }

    #[test]
    fn all_overlays_render_cleanly_on_tiny_20x8_and_standard_80x24_terminals() {
        let overlays = vec![
            Overlay::Help { scroll: 0 },
            Overlay::Lyrics {
                title: "Track".into(),
                author: "Artist".into(),
                loading: true,
                text: None,
                source: None,
                error: None,
                scroll: 0,
            },
            Overlay::Lyrics {
                title: "Track".into(),
                author: "Artist".into(),
                loading: false,
                text: Some("Line 1\nLine 2\nLine 3".into()),
                source: Some("Source: Musixmatch".into()),
                error: None,
                scroll: 1,
            },
            Overlay::AudioDevices {
                devices: vec![None, Some("USB DAC".into()), Some("HDMI".into())],
                selected: 1,
            },
            Overlay::AddToPlaylist {
                video: sample_video(),
                playlists: vec![],
                selected: 0,
            },
            Overlay::AddToPlaylist {
                video: sample_video(),
                playlists: vec![sample_playlist("Favorites", "VLPL123")],
                selected: 0,
            },
            Overlay::ConfirmDeleteCache {
                video: sample_video(),
            },
        ];

        for (w, h) in [(2, 2), (20, 8), (80, 24)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            for overlay in &overlays {
                terminal
                    .draw(|f| overlay.render(f, Some("USB DAC")))
                    .unwrap();
            }
        }
    }

    #[test]
    fn help_overlay_scrolls_and_closes() {
        let mut help = Overlay::Help { scroll: 0 };
        assert!(matches!(
            help.on_key_press(key(KeyCode::Down)),
            OverlayAction::None
        ));
        assert!(matches!(help, Overlay::Help { scroll: 1 }));

        assert!(matches!(
            help.on_key_press(key(KeyCode::PageDown)),
            OverlayAction::None
        ));
        assert!(matches!(help, Overlay::Help { scroll: 9 }));

        assert!(matches!(
            help.on_key_press(key(KeyCode::Home)),
            OverlayAction::None
        ));
        assert!(matches!(help, Overlay::Help { scroll: 0 }));

        assert!(matches!(
            help.on_key_press(key(KeyCode::Esc)),
            OverlayAction::Close
        ));
        assert!(matches!(
            help.on_key_press(key(KeyCode::Char('?'))),
            OverlayAction::Close
        ));
    }

    #[test]
    fn lyrics_overlay_scrolls_and_closes_on_y_or_esc() {
        let mut lyrics = Overlay::Lyrics {
            title: "Song".into(),
            author: "Band".into(),
            loading: false,
            text: Some("a\nb\nc\nd\ne".into()),
            source: Some("Source".into()),
            error: None,
            scroll: 0,
        };
        lyrics.on_key_press(key(KeyCode::Char('j')));
        assert!(matches!(lyrics, Overlay::Lyrics { scroll: 1, .. }));
        lyrics.on_key_press(key(KeyCode::Char('k')));
        assert!(matches!(lyrics, Overlay::Lyrics { scroll: 0, .. }));
        assert!(matches!(
            lyrics.on_key_press(key(KeyCode::Char('y'))),
            OverlayAction::Close
        ));
        assert!(matches!(
            lyrics.on_key_press(key(KeyCode::Esc)),
            OverlayAction::Close
        ));
    }

    #[test]
    fn audio_devices_overlay_navigates_and_dispatches_switch() {
        let mut picker = Overlay::AudioDevices {
            devices: vec![None, Some("Speakers".into()), Some("Headphones".into())],
            selected: 0,
        };
        picker.on_key_press(key(KeyCode::Up));
        assert!(matches!(picker, Overlay::AudioDevices { selected: 0, .. }));

        picker.on_key_press(key(KeyCode::Down));
        picker.on_key_press(key(KeyCode::Down));
        picker.on_key_press(key(KeyCode::Down)); // clamped at last item
        assert!(matches!(picker, Overlay::AudioDevices { selected: 2, .. }));

        match picker.on_key_press(key(KeyCode::Enter)) {
            OverlayAction::SendSoundAction(SoundAction::SwitchAudioDevice(dev)) => {
                assert_eq!(dev.as_deref(), Some("Headphones"));
            }
            other => panic!("expected SwitchAudioDevice, got {other:?}"),
        }

        assert!(matches!(
            picker.on_key_press(key(KeyCode::Esc)),
            OverlayAction::Close
        ));
    }

    #[test]
    fn add_to_playlist_handles_empty_and_selection() {
        let mut empty = Overlay::AddToPlaylist {
            video: sample_video(),
            playlists: vec![],
            selected: 0,
        };
        assert!(matches!(
            empty.on_key_press(key(KeyCode::Down)),
            OverlayAction::None
        ));
        assert!(matches!(
            empty.on_key_press(key(KeyCode::Enter)),
            OverlayAction::Close
        ));

        let mut picker = Overlay::AddToPlaylist {
            video: sample_video(),
            playlists: vec![
                sample_playlist("Chill", "VLPL1"),
                sample_playlist("Rock", "VLPL2"),
            ],
            selected: 0,
        };
        picker.on_key_press(key(KeyCode::Char('j')));
        match picker.on_key_press(key(KeyCode::Enter)) {
            OverlayAction::AddToPlaylist { playlist, video } => {
                assert_eq!(playlist.browse_id, "VLPL2");
                assert_eq!(video.video_id, "fJ9rUzIMcZQ");
            }
            other => panic!("expected AddToPlaylist, got {other:?}"),
        }
    }

    #[test]
    fn confirm_delete_cache_yes_and_no() {
        let mut confirm = Overlay::ConfirmDeleteCache {
            video: sample_video(),
        };
        assert!(matches!(
            confirm.on_key_press(key(KeyCode::Char('n'))),
            OverlayAction::Close
        ));
        assert!(matches!(
            confirm.on_key_press(key(KeyCode::Esc)),
            OverlayAction::Close
        ));
        match confirm.on_key_press(key(KeyCode::Char('y'))) {
            OverlayAction::SendSoundAction(SoundAction::DeleteFromCache(v)) => {
                assert_eq!(v.video_id, "fJ9rUzIMcZQ");
            }
            other => panic!("expected DeleteFromCache, got {other:?}"),
        }
    }

    #[test]
    fn lyrics_formatting_preserves_multiline_rtl_lines() {
        let rtl_body = "שלום עולם\nלילה טוב\nשיר חדש";
        let formatted = super::format_lyrics_content(rtl_body, Some("מקור: Musixmatch"));
        let lines: Vec<&str> = formatted.lines().collect();
        // 3 lyric lines + 1 blank separator line + 1 source line = 5 lines (never truncated to line 1)
        assert_eq!(
            lines.len(),
            5,
            "expected all RTL lines preserved: {lines:?}"
        );
        assert!(!lines[0].is_empty());
        assert!(!lines[1].is_empty());
        assert!(!lines[2].is_empty());
        assert!(lines[3].is_empty());
        assert!(lines[4].contains("Musixmatch"));

        // Also verify rendering multiline RTL lyrics never panics.
        let overlay = Overlay::Lyrics {
            title: "שיר".into(),
            author: "אמן".into(),
            loading: false,
            text: Some(rtl_body.into()),
            source: Some("מקור".into()),
            error: None,
            scroll: 0,
        };
        let mut terminal = Terminal::new(TestBackend::new(60, 16)).unwrap();
        terminal.draw(|f| overlay.render(f, None)).unwrap();
    }
}
