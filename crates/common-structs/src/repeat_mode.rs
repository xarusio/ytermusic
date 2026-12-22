use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    /// Cycles through repeat modes: `Off -> All -> One -> Off`.
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    /// Compact status-bar badge text (empty when `Off`).
    pub fn badge(self) -> &'static str {
        match self {
            Self::Off => "",
            Self::All => "RPT:ALL",
            Self::One => "RPT:1",
        }
    }

    /// Human-readable display label.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::All => "All",
            Self::One => "One",
        }
    }

    /// Canonical lowercase string representation for persistence.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::All => "all",
            Self::One => "one",
        }
    }

    /// Parses a string representation into `RepeatMode`, defaulting to `Off` for unrecognized input.
    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "all" => Self::All,
            "one" => Self::One,
            _ => Self::Off,
        }
    }
}

impl fmt::Display for RepeatMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

#[cfg(test)]
mod tests {
    use super::RepeatMode;

    #[test]
    fn default_is_off() {
        assert_eq!(RepeatMode::default(), RepeatMode::Off);
    }

    #[test]
    fn next_cycles_off_all_one_off() {
        assert_eq!(RepeatMode::Off.next(), RepeatMode::All);
        assert_eq!(RepeatMode::All.next(), RepeatMode::One);
        assert_eq!(RepeatMode::One.next(), RepeatMode::Off);
    }

    #[test]
    fn badges_and_display_names() {
        assert_eq!(RepeatMode::Off.badge(), "");
        assert_eq!(RepeatMode::All.badge(), "RPT:ALL");
        assert_eq!(RepeatMode::One.badge(), "RPT:1");

        assert_eq!(RepeatMode::Off.display_name(), "Off");
        assert_eq!(RepeatMode::All.display_name(), "All");
        assert_eq!(RepeatMode::One.display_name(), "One");

        assert_eq!(RepeatMode::Off.to_string(), "Off");
        assert_eq!(RepeatMode::All.to_string(), "All");
        assert_eq!(RepeatMode::One.to_string(), "One");
    }

    #[test]
    fn as_str_and_from_str_lossy_round_trip() {
        for mode in [RepeatMode::Off, RepeatMode::All, RepeatMode::One] {
            assert_eq!(RepeatMode::from_str_lossy(mode.as_str()), mode);
        }

        assert_eq!(RepeatMode::Off.as_str(), "off");
        assert_eq!(RepeatMode::All.as_str(), "all");
        assert_eq!(RepeatMode::One.as_str(), "one");

        assert_eq!(RepeatMode::from_str_lossy("ALL"), RepeatMode::All);
        assert_eq!(RepeatMode::from_str_lossy("  One\n"), RepeatMode::One);
        assert_eq!(RepeatMode::from_str_lossy("OFF"), RepeatMode::Off);
        assert_eq!(RepeatMode::from_str_lossy(""), RepeatMode::Off);
        assert_eq!(RepeatMode::from_str_lossy("unknown"), RepeatMode::Off);
    }
}
