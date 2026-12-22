use directories::ProjectDirs;
use ratatui::style::{Color, Modifier, Style};
use unicode_bidi::{BidiInfo, Level};

/// Get directories for the project for config, cache, etc.
pub fn get_project_dirs() -> Option<ProjectDirs> {
    ProjectDirs::from("com", "ccgauche", "ytermusic")
}

/// Returns true when the `NO_COLOR` environment variable is set to a non-empty value.
pub(crate) fn no_color_env_active() -> bool {
    std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty())
}

/// Invert a style
pub fn invert(style: Style) -> Style {
    if no_color_env_active() || matches!(style.fg, None | Some(Color::Reset)) {
        return style.add_modifier(Modifier::REVERSED);
    }
    if style.bg.is_none() {
        return Style {
            fg: Some(color_contrast(style.fg.unwrap_or(Color::Reset))),
            bg: style.fg,
            add_modifier: style.add_modifier,
            sub_modifier: style.sub_modifier,
            underline_color: style.underline_color,
        };
    }
    Style {
        fg: style.bg,
        bg: style.fg,
        add_modifier: style.add_modifier,
        sub_modifier: style.sub_modifier,
        underline_color: style.underline_color,
    }
}

/// Truncate a string to at most `max_chars` Unicode characters, appending `"…"`
/// when truncated and `max_chars > 0`. Never panics on zero width or multi-byte UTF-8.
#[allow(dead_code)]
pub fn truncate_ellipsis(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut iter = s.char_indices();
    let cut_byte = match iter.nth(max_chars - 1) {
        None => return s.to_string(),
        Some((idx, _)) => idx,
    };
    if iter.next().is_none() {
        return s.to_string();
    }
    let mut out = String::with_capacity(cut_byte + '…'.len_utf8());
    out.push_str(&s[..cut_byte]);
    out.push('…');
    out
}

/// Returns a color with a high contrast to the input color (white or black)
pub fn color_contrast(color: Color) -> Color {
    match color {
        Color::Black => Color::White,
        Color::White => Color::Black,
        Color::Red => Color::White,
        Color::Green => Color::Black,
        Color::Yellow => Color::Black,
        Color::Blue => Color::White,
        Color::Magenta => Color::White,
        Color::Cyan => Color::Black,
        Color::Gray => Color::White,
        Color::DarkGray => Color::Black,
        Color::LightRed => Color::White,
        Color::LightGreen => Color::Black,
        Color::LightYellow => Color::Black,
        Color::LightBlue => Color::White,
        Color::LightMagenta => Color::White,
        Color::LightCyan => Color::Black,
        Color::Indexed(v) => {
            if v < 8 {
                Color::White
            } else {
                Color::Black
            }
        }
        Color::Rgb(r, g, b) => {
            if r as u32 + g as u32 + b as u32 > 382 {
                Color::Black
            } else {
                Color::White
            }
        }
        Color::Reset => Color::Black,
    }
}

/// Reorder a string using the Unicode Bidirectional Algorithm.
/// This ensures RTL text (e.g. Hebrew, Arabic) displays correctly in the terminal.
pub fn to_bidi_string(s: &str) -> String {
    let bidi_info = BidiInfo::new(s, None);
    if let Some(para) = bidi_info.paragraphs.first() {
        if para.level != Level::ltr() {
            return bidi_info.reorder_line(para, para.range.clone()).to_string();
        }
        // Check if any character has RTL level even in an LTR paragraph
        let start = para.range.start;
        let end = para.range.end;
        if bidi_info.levels[start..end]
            .iter()
            .any(|l| *l != Level::ltr())
        {
            return bidi_info.reorder_line(para, para.range.clone()).to_string();
        }
    }
    s.to_string()
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::ffi::OsString;
    use std::sync::Mutex;

    static NO_COLOR_ENV_LOCK: Mutex<()> = Mutex::new(());

    struct EnvGuard(Option<OsString>);

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.0 {
                Some(prev) => std::env::set_var("NO_COLOR", prev),
                None => std::env::remove_var("NO_COLOR"),
            }
        }
    }

    pub(crate) fn with_no_color_env<F, R>(value: Option<&str>, f: F) -> R
    where
        F: FnOnce() -> R,
    {
        let _lock = NO_COLOR_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = EnvGuard(std::env::var_os("NO_COLOR"));
        match value {
            Some(v) => std::env::set_var("NO_COLOR", v),
            None => std::env::remove_var("NO_COLOR"),
        }
        f()
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::with_no_color_env;
    use super::*;

    #[test]
    fn invert_none_fg_uses_reversed_modifier() {
        with_no_color_env(None, || {
            let style = Style::default();
            let inverted = invert(style);
            assert_eq!(inverted.fg, None);
            assert_eq!(inverted.bg, None);
            assert!(inverted.add_modifier.contains(Modifier::REVERSED));
        });
    }

    #[test]
    fn invert_reset_fg_uses_reversed_modifier() {
        with_no_color_env(None, || {
            let style = Style::default()
                .fg(Color::Reset)
                .add_modifier(Modifier::BOLD);
            let inverted = invert(style);
            assert_eq!(inverted.fg, Some(Color::Reset));
            assert_eq!(inverted.bg, None);
            assert!(inverted.add_modifier.contains(Modifier::REVERSED));
            assert!(inverted.add_modifier.contains(Modifier::BOLD));
        });
    }

    #[test]
    fn invert_colored_style_uses_contrast_fg_and_original_bg() {
        with_no_color_env(None, || {
            let style = Style::default().fg(Color::Green);
            let inverted = invert(style);
            assert_eq!(inverted.fg, Some(Color::Black));
            assert_eq!(inverted.bg, Some(Color::Green));
            assert!(!inverted.add_modifier.contains(Modifier::REVERSED));
        });
    }

    #[test]
    fn invert_style_with_fg_and_bg_swaps_colors() {
        with_no_color_env(None, || {
            let style = Style::default().fg(Color::Yellow).bg(Color::Blue);
            let inverted = invert(style);
            assert_eq!(inverted.fg, Some(Color::Blue));
            assert_eq!(inverted.bg, Some(Color::Yellow));
        });
    }

    #[test]
    fn invert_respects_no_color_env() {
        with_no_color_env(Some("1"), || {
            let style = Style::default().fg(Color::Green);
            let inverted = invert(style);
            assert!(inverted.add_modifier.contains(Modifier::REVERSED));
            assert_eq!(inverted.bg, None);
        });
        // Empty NO_COLOR is treated as unset per no-color.org
        with_no_color_env(Some(""), || {
            let style = Style::default().fg(Color::Green);
            let inverted = invert(style);
            assert_eq!(inverted.fg, Some(Color::Black));
            assert_eq!(inverted.bg, Some(Color::Green));
        });
    }

    #[test]
    fn truncate_ellipsis_ascii() {
        assert_eq!(truncate_ellipsis("hello", 10), "hello");
        assert_eq!(truncate_ellipsis("hello", 5), "hello");
        assert_eq!(truncate_ellipsis("hello", 4), "hel…");
        assert_eq!(truncate_ellipsis("hello", 3), "he…");
        assert_eq!(truncate_ellipsis("hello", 2), "h…");
        assert_eq!(truncate_ellipsis("hello", 1), "…");
        assert_eq!(truncate_ellipsis("hello", 0), "");
        assert_eq!(truncate_ellipsis("", 0), "");
        assert_eq!(truncate_ellipsis("", 5), "");
    }

    #[test]
    fn truncate_ellipsis_multibyte_utf8() {
        let jp = "こんにちは世界";
        assert_eq!(truncate_ellipsis(jp, 7), jp);
        assert_eq!(truncate_ellipsis(jp, 4), "こんに…");
        assert_eq!(truncate_ellipsis(jp, 1), "…");
        assert_eq!(truncate_ellipsis(jp, 0), "");

        let emoji = "🎵🎶🎸🎹";
        assert_eq!(truncate_ellipsis(emoji, 4), emoji);
        assert_eq!(truncate_ellipsis(emoji, 3), "🎵🎶…");
        assert_eq!(truncate_ellipsis(emoji, 2), "🎵…");
        assert_eq!(truncate_ellipsis(emoji, 1), "…");
        assert_eq!(truncate_ellipsis(emoji, 0), "");

        let accented = "Café résumé";
        assert_eq!(truncate_ellipsis(accented, 5), "Café…");
    }
}
