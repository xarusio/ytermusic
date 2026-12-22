use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::{Alignment, Rect},
    widgets::{Block, BorderType, Borders, Paragraph, Wrap},
    Frame,
};

use crate::consts::CONFIG;

use super::{screen_area, EventResponse, ManagerMessage, Screen, Screens};

// Audio device lost or authentication required screen
pub struct DeviceLost {
    messages: Vec<String>,
    action: Option<ManagerMessage>,
    auth_mode: bool,
}

impl DeviceLost {
    #[allow(dead_code)]
    pub fn new() -> Self {
        Self {
            messages: Vec::new(),
            action: None,
            auth_mode: false,
        }
    }
}

impl Default for DeviceLost {
    fn default() -> Self {
        Self::new()
    }
}

impl Screen for DeviceLost {
    fn on_mouse_press(&mut self, _: crossterm::event::MouseEvent, _: &Rect) -> EventResponse {
        EventResponse::None
    }

    fn on_key_press(&mut self, key: KeyEvent, _: &Rect) -> EventResponse {
        if self.auth_mode {
            return match key.code {
                KeyCode::Enter | KeyCode::Char(' ') => EventResponse::Message(vec![
                    ManagerMessage::ChangeState(Screens::Playlist),
                    ManagerMessage::Toast("Running in offline mode".to_string()),
                ]),
                KeyCode::Char('l') | KeyCode::Char('L') => ManagerMessage::Relogin.event(),
                KeyCode::Esc | KeyCode::Char('q') => ManagerMessage::Quit.event(),
                _ => EventResponse::None,
            };
        }

        match key.code {
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(m) = self.action.take() {
                    EventResponse::Message(vec![m])
                } else {
                    ManagerMessage::RestartPlayer
                        .pass_to(Screens::MusicPlayer)
                        .event()
                }
            }
            KeyCode::Esc | KeyCode::Char('q') => ManagerMessage::Quit.event(),
            _ => EventResponse::None,
        }
    }

    fn render(&mut self, frame: &mut Frame) {
        let theme = CONFIG.player.resolved_styles();
        let area = screen_area(frame.size());
        let (title, body) = if self.auth_mode {
            (
                " Authentication Required (Offline Available) ",
                format!(
                    "{}\n\n[Enter] Continue offline (play cached music)\n[L] Sign in now\n[Esc] Quit",
                    self.messages.join("\n")
                ),
            )
        } else {
            (
                " Error ",
                format!(
                    "{}\n\nPress [Enter] or [Space] to retry.\nOr [Esc] to exit",
                    self.messages.join("\n")
                ),
            )
        };

        frame.render_widget(
            Paragraph::new(body)
                .style(theme.text_error)
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: false })
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_style(theme.text_next)
                        .title(title)
                        .border_type(BorderType::Plain),
                ),
            area,
        );
    }

    fn handle_global_message(&mut self, m: ManagerMessage) -> EventResponse {
        match m {
            ManagerMessage::AuthError(msg) => {
                self.messages.clear();
                self.messages.push(msg);
                self.action = None;
                self.auth_mode = true;
                EventResponse::Message(vec![ManagerMessage::ChangeState(Screens::DeviceLost)])
            }
            ManagerMessage::Error(a, m) => {
                self.auth_mode = false;
                self.action = *m;
                self.messages.push(a);
                EventResponse::Message(vec![ManagerMessage::ChangeState(Screens::DeviceLost)])
            }
            _ => EventResponse::None,
        }
    }

    fn close(&mut self, new_screen: Screens) -> EventResponse {
        if new_screen != Screens::DeviceLost {
            self.messages.clear();
            self.auth_mode = false;
        }
        EventResponse::None
    }

    fn open(&mut self) -> EventResponse {
        EventResponse::None
    }

    fn footer_hints(&self) -> String {
        if self.auth_mode {
            "[Enter] Continue offline  [L] Sign in now  [Esc] Quit".to_string()
        } else {
            "[Enter/Space] Retry  [Esc/q] Quit".to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::KeyModifiers;

    use super::*;

    #[test]
    fn auth_error_mode_handles_offline_relogin_and_quit() {
        let mut screen = DeviceLost::new();
        let rect = Rect::new(0, 0, 80, 24);

        let resp = screen.handle_global_message(ManagerMessage::AuthError("expired".to_string()));
        assert!(matches!(resp, EventResponse::Message(msgs) if msgs.len() == 1));
        assert!(screen.auth_mode);

        // Re-entering DeviceLost does not clear auth_mode or messages
        screen.close(Screens::DeviceLost);
        assert!(screen.auth_mode);
        assert_eq!(screen.messages.len(), 1);

        // Enter continues offline to Playlist with a Toast
        let enter_resp =
            screen.on_key_press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &rect);
        match enter_resp {
            EventResponse::Message(msgs) => {
                assert_eq!(msgs.len(), 2);
                assert!(matches!(
                    msgs[0],
                    ManagerMessage::ChangeState(Screens::Playlist)
                ));
                assert!(matches!(msgs[1], ManagerMessage::Toast(_)));
            }
            EventResponse::None => panic!("expected offline transition messages"),
        }

        // L triggers Relogin
        let relogin_resp =
            screen.on_key_press(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &rect);
        assert!(matches!(
            relogin_resp,
            EventResponse::Message(msgs) if matches!(msgs.first(), Some(ManagerMessage::Relogin))
        ));

        // Esc quits
        let esc_resp = screen.on_key_press(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &rect);
        assert!(matches!(
            esc_resp,
            EventResponse::Message(msgs) if matches!(msgs.first(), Some(ManagerMessage::Quit))
        ));

        // Leaving DeviceLost clears auth_mode and messages
        screen.close(Screens::Playlist);
        assert!(!screen.auth_mode);
        assert!(screen.messages.is_empty());
    }

    #[test]
    fn normal_error_mode_retries_and_quits() {
        let mut screen = DeviceLost::new();
        let rect = Rect::new(0, 0, 80, 24);
        screen.handle_global_message(ManagerMessage::Error(
            "audio lost".to_string(),
            Box::new(None),
        ));
        assert!(!screen.auth_mode);

        let retry = screen.on_key_press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &rect);
        assert!(matches!(
            retry,
            EventResponse::Message(msgs)
                if matches!(msgs.first(), Some(ManagerMessage::PassTo(Screens::MusicPlayer, _)))
        ));

        let quit =
            screen.on_key_press(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE), &rect);
        assert!(matches!(
            quit,
            EventResponse::Message(msgs) if matches!(msgs.first(), Some(ManagerMessage::Quit))
        ));
    }
}
