//! Every colour haest draws, named for what it says: the one place a
//! theme replaces (PLAN D85). Nothing else in haest names a colour; it asks
//! for a role here, or a tint of [`Palette`]. Bold, italic and dim are not
//! colours: they stay where they are used.
//!
//! The roles are the terminal's own 16 colours, so they follow its theme,
//! light or dark: one accent, and the colours that say how something went.
//! Code is coloured by a syntax theme of the terminal's colours too
//! ([`SYNTAX`]).
//!
//! The tints are the backgrounds haest draws on: a diff's rows (a dark red
//! under a removed line and a dark green under an added one, a stronger one
//! under the words that changed) and the bar under the human's turn.
//! 24-bit where the terminal says it takes it (`COLORTERM`), else the
//! 256-colour palette's nearest; light tints on a terminal that says its
//! background is light (`COLORFGBG`). Text on them keeps the terminal's own
//! 16 colours: on a dark tint, a changed line's code takes their bright
//! half, which reads on red and green where the dim half does not.

use two_face::theme::EmbeddedThemeName;

use crate::markdown::Color;

/// haest's one accent: code in the answer's prose and the human's `❯`.
pub(crate) const ACCENT: Color = Color::Cyan;
/// A call that worked, a task ticked off.
pub(crate) const SUCCESS: Color = Color::Green;
/// A call, a command or a turn that failed.
pub(crate) const ERROR: Color = Color::Red;
/// A warning: a guard's nudge, a turn stopped or interrupted.
pub(crate) const WARNING: Color = Color::Yellow;
/// A diff's removed line's number and sign.
pub(crate) const REMOVED: Color = Color::Red;
/// A diff's added line's number and sign.
pub(crate) const ADDED: Color = Color::Green;
/// The colours of code: bat's `ansi` theme, each one of the terminal's own.
pub(crate) const SYNTAX: EmbeddedThemeName = EmbeddedThemeName::Ansi;

/// The tints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Palette {
    pub(crate) removed: Color,
    pub(crate) removed_word: Color,
    pub(crate) added: Color,
    pub(crate) added_word: Color,
    /// Under the human's turn.
    bar: Color,
    /// The tints are dark: code on a changed line is drawn bright.
    dark: bool,
}

/// Claude Code's dark tints.
pub(crate) const DARK: Palette = Palette {
    removed: Color::Rgb(61, 1, 0),
    removed_word: Color::Rgb(92, 2, 0),
    added: Color::Rgb(2, 40, 0),
    added_word: Color::Rgb(4, 71, 0),
    bar: Color::Rgb(55, 55, 55),
    dark: true,
};

/// Their nearest in the 256-colour palette.
const DARK_256: Palette = Palette {
    removed: Color::Indexed(52),
    removed_word: Color::Indexed(88),
    added: Color::Indexed(22),
    added_word: Color::Indexed(28),
    bar: Color::Indexed(237),
    dark: true,
};

/// Under dark text on a light background.
const LIGHT: Palette = Palette {
    removed: Color::Rgb(255, 225, 225),
    removed_word: Color::Rgb(255, 185, 185),
    added: Color::Rgb(225, 250, 225),
    added_word: Color::Rgb(180, 240, 180),
    bar: Color::Rgb(235, 235, 235),
    dark: false,
};

const LIGHT_256: Palette = Palette {
    removed: Color::Indexed(224),
    removed_word: Color::Indexed(217),
    added: Color::Indexed(194),
    added_word: Color::Indexed(157),
    bar: Color::Indexed(254),
    dark: false,
};

impl Default for Palette {
    fn default() -> Self {
        DARK_256
    }
}

impl Palette {
    /// The one the terminal's variables (`var`) say it shows: 24-bit when
    /// `COLORTERM` is `truecolor` or `24bit`; light when `COLORFGBG`'s
    /// background is white (7 or 15), as rxvt, Konsole and iTerm2 set it.
    /// A light terminal that does not say so gets the dark tints.
    pub(crate) fn of(var: impl Fn(&str) -> Option<String>) -> Self {
        let full = var("COLORTERM").is_some_and(|c| c == "truecolor" || c == "24bit");
        let light = var("COLORFGBG")
            .and_then(|c| c.rsplit(';').next().map(str::to_owned))
            .is_some_and(|bg| bg == "7" || bg == "15");
        match (light, full) {
            (false, true) => DARK,
            (false, false) => DARK_256,
            (true, true) => LIGHT,
            (true, false) => LIGHT_256,
        }
    }

    /// The bar under the human's turn.
    pub(crate) fn bar(self) -> Color {
        self.bar
    }

    /// `fg`, a colour of code on a changed line's tint: on a dark tint,
    /// one of the terminal's six colours is its bright twin (`Indexed(9)`
    /// to `Indexed(14)`, the same colours as SGR 91 to 96), which reads
    /// there.
    pub(crate) fn on_change(self, fg: Color) -> Color {
        let bright = |n: u8| Color::Indexed(n + 8);
        match fg {
            _ if !self.dark => fg,
            Color::Red => bright(1),
            Color::Green => bright(2),
            Color::Yellow => bright(3),
            Color::Blue => bright(4),
            Color::Magenta => bright(5),
            Color::Cyan => bright(6),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(vars: &[(&str, &str)]) -> Palette {
        Palette::of(|name| {
            vars.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| (*v).to_owned())
        })
    }

    /// 24-bit only where the terminal says it takes it; light tints only
    /// where it says its background is light.
    #[test]
    fn the_terminal_picks_24_bit_and_light_tints() {
        assert_eq!(of(&[]), DARK_256);
        assert_eq!(of(&[("COLORTERM", "truecolor")]), DARK);
        assert_eq!(of(&[("COLORFGBG", "0;15")]), LIGHT_256);
        assert_eq!(
            of(&[("COLORTERM", "24bit"), ("COLORFGBG", "0;default;7")]),
            LIGHT
        );
        assert_eq!(of(&[("COLORFGBG", "15;0")]), DARK_256);
    }
}
