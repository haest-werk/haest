//! What the terminal says of itself (how deep its colors go, whether its
//! background is light), and the tints a palette of the terminal's own
//! colors draws on: Claude Code's, and their 256-color picks.

use crate::markdown::Color;

/// What the terminal says of itself, in its variables.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Terminal {
    /// It takes 24-bit color: `COLORTERM` is `truecolor` or `24bit`.
    pub(crate) full: bool,
    /// Its background is light: `COLORFGBG`'s is white (7 or 15), as rxvt,
    /// Konsole and iTerm2 set it. A light terminal that does not say so
    /// counts as dark.
    pub(crate) light: bool,
}

impl Terminal {
    /// As the terminal's variables (`var`) say.
    pub(crate) fn of(var: impl Fn(&str) -> Option<String>) -> Self {
        let full = var("COLORTERM").is_some_and(|c| c == "truecolor" || c == "24bit");
        let light = var("COLORFGBG")
            .and_then(|c| c.rsplit(';').next().map(str::to_owned))
            .is_some_and(|bg| bg == "7" || bg == "15");
        Self { full, light }
    }

    /// As this process's environment says.
    pub(crate) fn here() -> Self {
        Self::of(|name| std::env::var(name).ok())
    }
}

/// A diff's tints and the bar's, as the terminal's own colors get them.
pub(super) struct Tints {
    pub(super) removed: Color,
    pub(super) removed_word: Color,
    pub(super) added: Color,
    pub(super) added_word: Color,
    pub(super) bar: Color,
}

/// Claude Code's dark tints.
const DARK: Tints = Tints {
    removed: Color::Rgb(61, 1, 0),
    removed_word: Color::Rgb(92, 2, 0),
    added: Color::Rgb(2, 40, 0),
    added_word: Color::Rgb(4, 71, 0),
    bar: Color::Rgb(55, 55, 55),
};

/// Their nearest in the 256-color palette, picked by eye: the nearest by
/// distance turns a dark green gray.
const DARK_256: Tints = Tints {
    removed: Color::Indexed(52),
    removed_word: Color::Indexed(88),
    added: Color::Indexed(22),
    added_word: Color::Indexed(28),
    bar: Color::Indexed(237),
};

/// Under dark text on a light background.
const LIGHT: Tints = Tints {
    removed: Color::Rgb(255, 225, 225),
    removed_word: Color::Rgb(255, 185, 185),
    added: Color::Rgb(225, 250, 225),
    added_word: Color::Rgb(180, 240, 180),
    bar: Color::Rgb(235, 235, 235),
};

const LIGHT_256: Tints = Tints {
    removed: Color::Indexed(224),
    removed_word: Color::Indexed(217),
    added: Color::Indexed(194),
    added_word: Color::Indexed(157),
    bar: Color::Indexed(254),
};

impl Tints {
    /// The tints for a `dark` background, 24-bit where `full`.
    pub(super) const fn of(dark: bool, full: bool) -> &'static Self {
        match (dark, full) {
            (true, true) => &DARK,
            (true, false) => &DARK_256,
            (false, true) => &LIGHT,
            (false, false) => &LIGHT_256,
        }
    }
}
