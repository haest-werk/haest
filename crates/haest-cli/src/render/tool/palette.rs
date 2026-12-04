//! The backgrounds a diff's rows are drawn on: a dark red under a removed
//! line and a dark green under an added one, a stronger one under the
//! words that changed. 24-bit where the terminal says it takes it
//! (`COLORTERM`), else the 256-colour palette's nearest; light tints on a
//! terminal that says its background is light (`COLORFGBG`). The marks'
//! text and the line numbers keep the terminal's own 16 colours.

use crate::markdown::Color;

/// A diff's backgrounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Palette {
    pub(super) removed: Color,
    pub(super) removed_word: Color,
    pub(super) added: Color,
    pub(super) added_word: Color,
}

/// Claude Code's dark tints.
pub(super) const DARK: Palette = Palette {
    removed: Color::Rgb(61, 1, 0),
    removed_word: Color::Rgb(92, 2, 0),
    added: Color::Rgb(2, 40, 0),
    added_word: Color::Rgb(4, 71, 0),
};

/// Their nearest in the 256-colour palette.
const DARK_256: Palette = Palette {
    removed: Color::Indexed(52),
    removed_word: Color::Indexed(88),
    added: Color::Indexed(22),
    added_word: Color::Indexed(28),
};

/// Under dark text on a light background.
const LIGHT: Palette = Palette {
    removed: Color::Rgb(255, 225, 225),
    removed_word: Color::Rgb(255, 185, 185),
    added: Color::Rgb(225, 250, 225),
    added_word: Color::Rgb(180, 240, 180),
};

const LIGHT_256: Palette = Palette {
    removed: Color::Indexed(224),
    removed_word: Color::Indexed(217),
    added: Color::Indexed(194),
    added_word: Color::Indexed(157),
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
