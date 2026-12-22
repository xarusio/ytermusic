pub mod device_lost;
pub mod item_list;
pub mod list_selector;
pub mod music_player;
pub mod overlays;
pub mod playlist;
pub mod playlist_view;
pub mod search;
pub mod vertical_gauge;

use std::{
    io::{self},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyEvent, KeyEventKind, KeyModifiers,
        MouseEvent, MouseEventKind,
    },
    execute,
    terminal::{
        disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen, SetTitle,
    },
};
use flume::{Receiver, Sender};
use ratatui::{
    backend::CrosstermBackend,
    layout::Rect,
    widgets::{Clear, Paragraph},
    Frame, Terminal,
};
use ytpapi2::YoutubeMusicVideoRef;

use crate::{
    config::KeyAction,
    consts::CONFIG,
    is_shutdown_sent, shutdown,
    structures::sound_action::SoundAction,
    systems::player::PlayerState,
    tasks::api,
    term::{
        overlays::{Overlay, OverlayAction},
        playlist::PLAYER_RUNNING,
        playlist_view::PlaylistView,
    },
    utils::truncate_ellipsis,
};

use self::{device_lost::DeviceLost, playlist::Chooser, search::Search};

const TOAST_DURATION: Duration = Duration::from_secs(3);

// A trait to handle the different screens
pub trait Screen {
    fn on_mouse_press(&mut self, mouse_event: MouseEvent, frame_data: &Rect) -> EventResponse;
    fn on_key_press(&mut self, mouse_event: KeyEvent, frame_data: &Rect) -> EventResponse;
    fn render(&mut self, frame: &mut Frame);
    fn handle_global_message(&mut self, message: ManagerMessage) -> EventResponse;
    fn close(&mut self, new_screen: Screens) -> EventResponse;
    fn open(&mut self) -> EventResponse;
    fn footer_hints(&self) -> String {
        String::new()
    }
    fn is_text_input_active(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone)]
pub enum EventResponse {
    Message(Vec<ManagerMessage>),
    None,
}

// A message that can be sent to the manager
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum ManagerMessage {
    Error(String, Box<Option<ManagerMessage>>),
    PassTo(Screens, Box<ManagerMessage>),
    Inspect(String, Screens, Vec<YoutubeMusicVideoRef>),
    ChangeState(Screens),
    SearchFrom(Screens),
    PlayerFrom(Screens),
    #[allow(dead_code)]
    PlaylistFrom(Screens),
    RestartPlayer,
    Quit,
    AddElementToChooser((String, Vec<YoutubeMusicVideoRef>)),
    Toast(String),
    AuthError(String),
    Relogin,
    OpenLyricsLoading {
        title: String,
        author: String,
    },
    ShowLyrics {
        title: String,
        author: String,
        lyrics: Option<ytpapi2::Lyrics>,
        error: Option<String>,
    },
    OpenAudioDevicePicker,
    OpenAddToPlaylist(YoutubeMusicVideoRef),
    OpenConfirmDeleteCache(YoutubeMusicVideoRef),
    AddSessionResumeToChooser(database::SessionState),
    SetApiStatus(String),
}

impl ManagerMessage {
    pub fn pass_to(self, screen: Screens) -> Self {
        Self::PassTo(screen, Box::new(self))
    }
    pub fn event(self) -> EventResponse {
        EventResponse::Message(vec![self])
    }
}

// The different screens
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Screens {
    MusicPlayer = 0x0,
    Playlist = 0x1,
    Search = 0x2,
    DeviceLost = 0x3,
    PlaylistViewer = 0x4,
}

// The screen manager that handles the different screens
pub struct Manager {
    music_player: PlayerState,
    chooser: Chooser,
    search: Search,
    device_lost: DeviceLost,
    current_screen: Screens,
    playlist_viewer: PlaylistView,
    overlay: Option<Overlay>,
    toast: Option<(String, Instant)>,
    api_status: String,
    last_title: String,
    relogin_requested: bool,
}

impl Manager {
    pub async fn new(action_sender: Sender<SoundAction>, music_player: PlayerState) -> Self {
        Self {
            music_player,
            chooser: Chooser::new(action_sender.clone()),
            playlist_viewer: PlaylistView::new(action_sender.clone()),
            search: Search::new(action_sender),
            current_screen: Screens::Playlist,
            device_lost: DeviceLost::new(),
            overlay: None,
            toast: None,
            api_status: String::new(),
            last_title: String::new(),
            relogin_requested: false,
        }
    }

    pub fn current_screen(&mut self) -> &mut dyn Screen {
        self.get_screen(self.current_screen)
    }

    pub fn get_screen(&mut self, screen: Screens) -> &mut dyn Screen {
        match screen {
            Screens::MusicPlayer => &mut self.music_player,
            Screens::Playlist => &mut self.chooser,
            Screens::Search => &mut self.search,
            Screens::DeviceLost => &mut self.device_lost,
            Screens::PlaylistViewer => &mut self.playlist_viewer,
        }
    }

    pub fn set_current_screen(&mut self, screen: Screens) {
        self.current_screen = screen;
        let k = self.current_screen().open();
        self.handle_event(k);
    }

    pub fn handle_event(&mut self, event: EventResponse) -> bool {
        match event {
            EventResponse::Message(messages) => {
                for message in messages {
                    if self.handle_manager_message(message) {
                        return true;
                    }
                }
            }
            EventResponse::None => {}
        }
        false
    }

    pub fn handle_manager_message(&mut self, e: ManagerMessage) -> bool {
        match e {
            ManagerMessage::PassTo(e, a) => {
                let rs = self.get_screen(e).handle_global_message(*a);
                self.handle_event(rs);
            }
            ManagerMessage::Quit => {
                let c = self.current_screen;
                self.current_screen().close(c);
                return true;
            }
            ManagerMessage::ChangeState(e) => {
                if self.current_screen != e {
                    self.current_screen().close(e);
                    self.set_current_screen(e);
                }
            }
            ManagerMessage::SearchFrom(e) => {
                self.current_screen().close(Screens::Search);
                self.search.goto = e;
                self.set_current_screen(Screens::Search);
            }
            ManagerMessage::PlayerFrom(e) => {
                self.current_screen().close(Screens::MusicPlayer);
                self.music_player.goto = e;
                self.set_current_screen(Screens::MusicPlayer);
            }
            ManagerMessage::PlaylistFrom(e) => {
                self.current_screen().close(Screens::Playlist);
                self.chooser.goto = e;
                self.set_current_screen(Screens::Playlist);
            }
            ManagerMessage::Toast(msg) => {
                self.toast = Some((msg, Instant::now()));
            }
            ManagerMessage::SetApiStatus(status) => {
                self.api_status = status.clone();
                let rs_playlist = self
                    .get_screen(Screens::Playlist)
                    .handle_global_message(ManagerMessage::SetApiStatus(status.clone()));
                self.handle_event(rs_playlist);
                let rs_search = self
                    .get_screen(Screens::Search)
                    .handle_global_message(ManagerMessage::SetApiStatus(status));
                self.handle_event(rs_search);
            }
            ManagerMessage::AuthError(msg) => {
                let rs = self
                    .get_screen(Screens::DeviceLost)
                    .handle_global_message(ManagerMessage::AuthError(msg));
                self.handle_event(rs);
                if self.current_screen != Screens::DeviceLost {
                    self.current_screen().close(Screens::DeviceLost);
                    self.set_current_screen(Screens::DeviceLost);
                }
            }
            ManagerMessage::Relogin => {
                self.relogin_requested = true;
            }
            ManagerMessage::OpenLyricsLoading { title, author } => {
                self.overlay = Some(Overlay::Lyrics {
                    title,
                    author,
                    loading: true,
                    text: None,
                    source: None,
                    error: None,
                    scroll: 0,
                });
            }
            ManagerMessage::ShowLyrics {
                title,
                author,
                lyrics,
                error,
            } => {
                let (text, source) = match lyrics {
                    Some(l) => (Some(l.text), l.source),
                    None => (None, None),
                };
                self.overlay = Some(Overlay::Lyrics {
                    title,
                    author,
                    loading: false,
                    text,
                    source,
                    error,
                    scroll: 0,
                });
            }
            ManagerMessage::OpenAudioDevicePicker => {
                let mut devices: Vec<Option<String>> = vec![None];
                for name in player::Player::list_output_devices() {
                    devices.push(Some(name));
                }
                let current = self.music_player.sink.current_device_name();
                let selected = current
                    .and_then(|cur| devices.iter().position(|d| d.as_deref() == Some(cur)))
                    .unwrap_or(0);
                self.overlay = Some(Overlay::AudioDevices { devices, selected });
            }
            ManagerMessage::OpenAddToPlaylist(video) => {
                let playlists = api::EDITABLE_PLAYLISTS
                    .read()
                    .map(|guard| guard.clone())
                    .unwrap_or_default();
                self.overlay = Some(Overlay::AddToPlaylist {
                    video,
                    playlists,
                    selected: 0,
                });
            }
            ManagerMessage::OpenConfirmDeleteCache(video) => {
                self.overlay = Some(Overlay::ConfirmDeleteCache { video });
            }
            ManagerMessage::AddSessionResumeToChooser(session) => {
                if CONFIG.global.resume_last_session
                    && !session.queue.is_empty()
                    && !PLAYER_RUNNING.load(Ordering::Relaxed)
                {
                    let _ = self
                        .music_player
                        .soundaction_sender
                        .send(SoundAction::RestoreSession(session));
                    self.toast = Some(("Resumed last session".to_string(), Instant::now()));
                    self.current_screen().close(Screens::MusicPlayer);
                    self.set_current_screen(Screens::MusicPlayer);
                } else {
                    let rs = self
                        .get_screen(Screens::Playlist)
                        .handle_global_message(ManagerMessage::AddSessionResumeToChooser(session));
                    self.handle_event(rs);
                }
            }
            e => {
                return self.handle_manager_message(ManagerMessage::PassTo(
                    Screens::DeviceLost,
                    Box::new(ManagerMessage::Error(
                        format!(
                        "Invalid manager message (Forward the message to a screen maybe):\n{e:?}"
                    ),
                        Box::new(None),
                    )),
                ));
            }
        }
        false
    }

    fn active_toast(&mut self) -> Option<&str> {
        if let Some((_, ts)) = &self.toast {
            if ts.elapsed() >= TOAST_DURATION {
                self.toast = None;
            }
        }
        self.toast.as_ref().map(|(msg, _)| msg.as_str())
    }

    fn compute_terminal_title(&self) -> String {
        let track = self
            .music_player
            .current()
            .map(|t| (t.author.as_str(), t.title.as_str()));
        format_terminal_title(
            track,
            self.music_player.is_buffering_current(),
            self.music_player.sink.is_paused(),
            self.music_player.sink.is_finished(),
            CONFIG.player.ascii_icons,
        )
    }

    fn render_footer(&mut self, frame: &mut Frame) {
        let total = frame.size();
        if total.height < 6 || total.width == 0 {
            return;
        }
        let toast_text = self.active_toast().map(str::to_owned);
        let has_toast = toast_text.is_some();
        let has_status = !self.api_status.trim().is_empty();
        if !CONFIG.player.show_footer_hints && !has_toast && !has_status {
            return;
        }

        let footer_rect = Rect {
            x: total.x,
            y: total.y + total.height - 1,
            width: total.width,
            height: 1,
        };
        let resolved = CONFIG.player.resolved_styles();
        frame.render_widget(Clear, footer_rect);

        if let Some(msg) = toast_text {
            let line = truncate_ellipsis(&format!(" {msg}"), footer_rect.width as usize);
            frame.render_widget(Paragraph::new(line).style(resolved.toast), footer_rect);
        } else {
            let hints = if CONFIG.player.show_footer_hints {
                self.current_screen().footer_hints()
            } else {
                String::new()
            };
            let line = format_footer_line(&hints, &self.api_status, footer_rect.width as usize);
            frame.render_widget(Paragraph::new(line).style(resolved.footer), footer_rect);
        }
    }

    fn handle_overlay_action(&mut self, action: OverlayAction) {
        match action {
            OverlayAction::None => {}
            OverlayAction::Close => {
                self.overlay = None;
            }
            OverlayAction::SendSoundAction(sa) => {
                self.overlay = None;
                let _ = self.music_player.soundaction_sender.send(sa);
            }
            OverlayAction::AddToPlaylist { playlist, video } => {
                self.overlay = None;
                api::spawn_add_to_playlist(playlist, video, self.music_player.updater.clone());
            }
        }
    }

    fn perform_relogin(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    ) -> io::Result<()> {
        self.relogin_requested = false;
        self.overlay = None;

        disable_raw_mode()?;
        execute!(
            terminal.backend_mut(),
            LeaveAlternateScreen,
            DisableMouseCapture
        )?;
        terminal.show_cursor()?;

        match crate::auth::run_login_command(None) {
            Ok(()) => {
                self.toast = Some(("Signed in — reconnecting...".to_string(), Instant::now()));
            }
            Err(err) => {
                eprintln!("\nSign-in failed: {err}");
                eprintln!("Press Enter to return to YTerMusic...");
                let mut line = String::new();
                let _ = io::stdin().read_line(&mut line);
                self.toast = Some((format!("Sign-in failed: {err}"), Instant::now()));
            }
        }

        enable_raw_mode()?;
        execute!(
            terminal.backend_mut(),
            EnterAlternateScreen,
            EnableMouseCapture
        )?;
        terminal.clear()?;

        // Drain any buffered key events left over from the login prompt.
        while event::poll(Duration::from_millis(0))? {
            let _ = event::read()?;
        }

        self.current_screen().close(Screens::Playlist);
        self.set_current_screen(Screens::Playlist);
        api::retry_api_connection(self.music_player.updater.clone());
        Ok(())
    }

    /// The main loop of the manager
    pub fn run(&mut self, updater: &Receiver<ManagerMessage>) -> Result<(), io::Error> {
        // setup terminal
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
        let backend = CrosstermBackend::new(stdout);
        let mut terminal = Terminal::new(backend)?;

        // create app and run it
        let tick_rate = Duration::from_millis(250);

        let mut last_tick = Instant::now();
        'a: loop {
            if is_shutdown_sent() {
                break;
            }
            while let Ok(e) = updater.try_recv() {
                if self.handle_manager_message(e) {
                    break 'a;
                }
            }
            if self.relogin_requested {
                self.perform_relogin(&mut terminal)?;
                continue;
            }

            let rectsize = terminal.size()?;
            terminal.draw(|f| {
                self.music_player.update();
                self.current_screen().render(f);
                self.render_footer(f);
                if let Some(overlay) = &self.overlay {
                    let active_device = self.music_player.sink.current_device_name();
                    overlay.render(f, active_device);
                }
            })?;

            if CONFIG.player.terminal_title {
                let title = self.compute_terminal_title();
                if title != self.last_title {
                    let _ = execute!(terminal.backend_mut(), SetTitle(&title));
                    self.last_title = title;
                }
            }

            let timeout = tick_rate
                .checked_sub(last_tick.elapsed())
                .unwrap_or_else(|| Duration::from_secs(0));
            if crossterm::event::poll(timeout)? {
                match event::read()? {
                    Event::Key(key) if key.kind != KeyEventKind::Release => {
                        if (key.code == event::KeyCode::Char('c')
                            || key.code == event::KeyCode::Char('d'))
                            && key.modifiers == KeyModifiers::CONTROL
                        {
                            break;
                        }
                        if let Some(overlay) = self.overlay.as_mut() {
                            let action = overlay.on_key_press(key);
                            self.handle_overlay_action(action);
                            continue;
                        }
                        if !self.current_screen().is_text_input_active() {
                            if CONFIG.keybindings.matches(KeyAction::Help, key) {
                                self.overlay = Some(Overlay::Help { scroll: 0 });
                                continue;
                            }
                            if CONFIG.keybindings.matches(KeyAction::Quit, key) {
                                break;
                            }
                        }
                        let k = self.current_screen().on_key_press(key, &rectsize);
                        if self.handle_event(k) {
                            break;
                        }
                    }
                    Event::Mouse(mouse) => {
                        if let Some(overlay) = self.overlay.as_mut() {
                            match mouse.kind {
                                MouseEventKind::ScrollUp => overlay.on_mouse_scroll(true),
                                MouseEventKind::ScrollDown => overlay.on_mouse_scroll(false),
                                _ => {}
                            }
                            continue;
                        }
                        let k = self.current_screen().on_mouse_press(mouse, &rectsize);
                        if self.handle_event(k) {
                            break;
                        }
                    }
                    _ => (),
                }
            }
            if self.relogin_requested {
                self.perform_relogin(&mut terminal)?;
                continue;
            }
            if last_tick.elapsed() >= tick_rate {
                last_tick = Instant::now();
                crate::release_memory();
            }
        }

        self.music_player.save_session();

        // restore terminal
        if CONFIG.player.terminal_title {
            let _ = execute!(terminal.backend_mut(), SetTitle("YTerMusic"));
        }
        disable_raw_mode()?;
        execute!(
            terminal.backend_mut(),
            LeaveAlternateScreen,
            DisableMouseCapture
        )?;
        terminal.show_cursor()?;

        shutdown();

        Ok(())
    }
}

// UTILS SECTION TO SPLIT THE TERMINAL INTO DIFFERENT PARTS

pub fn screen_area_with_footer(total: Rect, show_footer_hints: bool) -> Rect {
    if show_footer_hints && total.height >= 6 {
        Rect {
            height: total.height - 1,
            ..total
        }
    } else {
        total
    }
}

pub fn screen_area(total: Rect) -> Rect {
    screen_area_with_footer(total, CONFIG.player.show_footer_hints)
}

pub fn format_footer_line(hints: &str, api_status: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let hints = hints.trim();
    let status = api_status.trim();
    if status.is_empty() {
        return truncate_ellipsis(hints, width);
    }
    if hints.is_empty() {
        return truncate_ellipsis(status, width);
    }
    let status_chars = status.chars().count();
    if width > status_chars + 4 {
        let max_hints = width - status_chars - 2;
        let left = truncate_ellipsis(hints, max_hints);
        let left_chars = left.chars().count();
        let pad = width.saturating_sub(left_chars + status_chars).max(2);
        format!("{left}{}{status}", " ".repeat(pad))
    } else {
        truncate_ellipsis(&format!("{status} | {hints}"), width)
    }
}

pub fn format_terminal_title(
    track: Option<(&str, &str)>,
    is_buffering: bool,
    is_paused: bool,
    is_finished: bool,
    ascii_icons: bool,
) -> String {
    match track {
        Some((author, title)) => {
            let prefix = if is_buffering {
                "[BUFFERING]"
            } else if is_finished {
                "[STOPPED]"
            } else if is_paused {
                "[PAUSED]"
            } else if ascii_icons {
                ">"
            } else {
                "▶"
            };
            format!("{prefix} {author} - {title} | YTerMusic")
        }
        None => "YTerMusic".to_string(),
    }
}

pub fn split_y_start(f: Rect, start_size: u16) -> [Rect; 2] {
    let mut rectlistvol = f;
    rectlistvol.height = start_size;
    let mut rectprogress = f;
    rectprogress.y += start_size;
    rectprogress.height = rectprogress.height.saturating_sub(start_size);
    [rectlistvol, rectprogress]
}
pub fn split_y(f: Rect, end_size: u16) -> [Rect; 2] {
    let mut rectlistvol = f;
    rectlistvol.height = rectlistvol.height.saturating_sub(end_size);
    let mut rectprogress = f;
    rectprogress.y += rectprogress.height.saturating_sub(end_size);
    rectprogress.height = end_size;
    [rectlistvol, rectprogress]
}
pub fn split_x(f: Rect, end_size: u16) -> [Rect; 2] {
    let mut rectlistvol = f;
    rectlistvol.width = rectlistvol.width.saturating_sub(end_size);
    let mut rectprogress = f;
    rectprogress.x += rectprogress.width.saturating_sub(end_size);
    rectprogress.width = end_size;
    [rectlistvol, rectprogress]
}

pub fn rect_contains(rect: &Rect, x: u16, y: u16, margin: u16) -> bool {
    rect.x + margin <= x
        && x <= rect.x + rect.width.saturating_sub(margin)
        && rect.y + margin <= y
        && y <= rect.y + rect.height.saturating_sub(margin)
}

pub fn relative_pos(rect: &Rect, x: u16, y: u16, margin: u16) -> (u16, u16) {
    (
        x.saturating_sub(rect.x + margin),
        y.saturating_sub(rect.y + margin),
    )
}

#[cfg(test)]
mod tests {
    use ratatui::layout::Rect;

    use super::{format_footer_line, format_terminal_title, screen_area_with_footer};

    #[test]
    fn screen_area_reserves_footer_only_when_enabled_and_tall_enough() {
        let tall = Rect::new(0, 0, 80, 24);
        assert_eq!(screen_area_with_footer(tall, true), Rect::new(0, 0, 80, 23));
        assert_eq!(screen_area_with_footer(tall, false), tall);

        let min_tall = Rect::new(0, 0, 80, 6);
        assert_eq!(
            screen_area_with_footer(min_tall, true),
            Rect::new(0, 0, 80, 5)
        );

        let short = Rect::new(0, 0, 80, 5);
        assert_eq!(screen_area_with_footer(short, true), short);

        let zero = Rect::new(0, 0, 0, 0);
        assert_eq!(screen_area_with_footer(zero, true), zero);
    }

    #[test]
    fn footer_line_aligns_status_and_truncates_safely() {
        assert_eq!(format_footer_line("[?] Help", "", 40), "[?] Help");
        assert_eq!(format_footer_line("", "Offline mode", 40), "Offline mode");
        assert_eq!(format_footer_line("[?] Help", "Offline", 0), "");

        let combined = format_footer_line("[space] Play  [?] Help", "Offline", 40);
        assert_eq!(combined.chars().count(), 40);
        assert!(combined.starts_with("[space] Play  [?] Help"));
        assert!(combined.ends_with("Offline"));

        let narrow = format_footer_line("[space] Play  [?] Help", "Offline mode", 14);
        assert!(narrow.chars().count() <= 14);
    }

    #[test]
    fn terminal_title_reflects_playback_state_and_ascii_mode() {
        assert_eq!(
            format_terminal_title(None, false, false, true, false),
            "YTerMusic"
        );
        assert_eq!(
            format_terminal_title(Some(("Queen", "Radio Ga Ga")), false, false, false, false),
            "▶ Queen - Radio Ga Ga | YTerMusic"
        );
        assert_eq!(
            format_terminal_title(Some(("Queen", "Radio Ga Ga")), false, false, false, true),
            "> Queen - Radio Ga Ga | YTerMusic"
        );
        assert_eq!(
            format_terminal_title(Some(("Queen", "Radio Ga Ga")), false, true, false, false),
            "[PAUSED] Queen - Radio Ga Ga | YTerMusic"
        );
        assert_eq!(
            format_terminal_title(Some(("Queen", "Radio Ga Ga")), false, true, true, false),
            "[STOPPED] Queen - Radio Ga Ga | YTerMusic"
        );
        assert_eq!(
            format_terminal_title(Some(("Queen", "Radio Ga Ga")), true, false, false, false),
            "[BUFFERING] Queen - Radio Ga Ga | YTerMusic"
        );
    }
}
