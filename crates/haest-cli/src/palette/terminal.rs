//! What the terminal says of itself (how deep its colors go, whether its
//! background is light), and the tints a palette of the terminal's own
//! colors draws on: Claude Code's, and their 256-color picks.

use std::sync::OnceLock;

use super::{
    background,
    rgb::{self, Rgb},
};
use crate::markdown::Color;

/// What the terminal says of itself: in its variables, and its background
/// when it was queried ([`Terminal::queried`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Terminal {
    /// It takes 24-bit color: `COLORTERM` is `truecolor` or `24bit`.
    pub(crate) full: bool,
    /// The side of light and dark its background is on, as far as it says.
    pub(crate) side: Side,
}

/// The side of light and dark a terminal's background is on: as it
/// answered OSC 11; else as `COLORFGBG` says (its last field, the
/// background's number: 7 or 15 light, as rxvt, Konsole and iTerm2 set
/// it, any other number dark); else unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Side {
    /// It said neither: drawn as on a dark one, but for a tint only a
    /// background of its own gets (a code block's, D78).
    #[default]
    Unknown,
    Dark,
    Light,
}

/// The terminal's background as it answered, once it was queried; None
/// inside when it did not answer.
static ANSWERED: OnceLock<Option<Rgb>> = OnceLock::new();

impl Terminal {
    /// As the terminal's variables (`var`) say, and `background`, the
    /// color it answered it has.
    pub(crate) fn of(var: impl Fn(&str) -> Option<String>, background: Option<Rgb>) -> Self {
        let full = var("COLORTERM").is_some_and(|c| c == "truecolor" || c == "24bit");
        let said = || {
            let colors = var("COLORFGBG")?;
            let bg: u8 = colors.rsplit(';').next()?.parse().ok()?;
            Some(if bg == 7 || bg == 15 {
                Side::Light
            } else {
                Side::Dark
            })
        };
        let side = match background {
            Some(bg) if rgb::dark(bg) => Side::Dark,
            Some(_) => Side::Light,
            None => said().unwrap_or_default(),
        };
        Self { full, side }
    }

    /// Its background is light, as far as it says: light tints. One that
    /// said neither gets the dark ones, Claude Code's.
    pub(crate) fn light(self) -> bool {
        self.side == Side::Light
    }

    /// As this process's environment says, and the background the terminal
    /// answered if it was queried: never queries it.
    pub(crate) fn here() -> Self {
        Self::of(env, ANSWERED.get().copied().flatten())
    }

    /// [`Terminal::here`], the terminal queried its background first, the
    /// first time only: only where haest draws in color, since a terminal
    /// that answers neither question holds haest up (`background.rs`).
    pub(crate) fn queried() -> Self {
        ANSWERED.get_or_init(|| crate::tui::blocking(|| background::query(env)));
        Self::here()
    }
}

/// This process's environment variable `name`.
fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::{Palette, tests::vars};

    /// 24-bit only where the terminal says it takes it; its side as
    /// `COLORFGBG`'s background number says, unknown where it names none.
    #[test]
    fn the_terminal_says_how_deep_and_which_side() {
        let of = |env: &[(&str, &str)]| Terminal::of(vars(env), None);
        let t = |full, side| Terminal { full, side };
        assert_eq!(of(&[]), t(false, Side::Unknown));
        assert_eq!(of(&[("COLORTERM", "truecolor")]), t(true, Side::Unknown));
        assert_eq!(of(&[("COLORFGBG", "0;15")]), t(false, Side::Light));
        assert_eq!(
            of(&[("COLORTERM", "24bit"), ("COLORFGBG", "0;default;7")]),
            t(true, Side::Light)
        );
        assert_eq!(of(&[("COLORFGBG", "15;0")]), t(false, Side::Dark));
        assert_eq!(of(&[("COLORFGBG", "15;default")]), t(false, Side::Unknown));
        assert!(!t(true, Side::Unknown).light(), "dark tints when unknown");
    }

    /// A light terminal that sets no `COLORFGBG` (macOS Terminal.app, most of
    /// Linux's) but answers that its background is white gets `ansi`'s light
    /// tints: dark ones under its dark text are unreadable (I2).
    #[test]
    fn a_light_terminal_that_answers_gets_light_tints() {
        let env = [
            ("TERM", "xterm-256color"),
            ("TERM_PROGRAM", "Apple_Terminal"),
            ("COLORTERM", "truecolor"),
        ];
        let terminal = Terminal::of(vars(&env), Some((255, 255, 255)));
        let p = Palette::ansi(terminal);
        let light = Tints::of(false, true);
        let drawn = [p.removed.row, p.removed.word, p.added.row, p.added.word];
        let wanted = [
            light.removed,
            light.removed_word,
            light.added,
            light.added_word,
        ];
        assert_eq!(drawn, wanted, "{terminal:?}");
        assert_eq!(p.bar.on, light.bar);
    }

    /// Light or dark: the terminal's answer first, then `COLORFGBG`, else
    /// unknown. The answer is light from a relative luminance of a half.
    #[test]
    fn the_answer_comes_before_colorfgbg_and_unknown_is_last() {
        let side = |env: &[(&str, &str)], bg| Terminal::of(vars(env), bg).side;
        let light = |env: &[(&str, &str)], bg| side(env, bg) == Side::Light;
        let (white_bg, black_bg) = (&[("COLORFGBG", "0;15")][..], &[("COLORFGBG", "15;0")][..]);
        assert!(light(black_bg, Some((255, 255, 255))), "the answer wins");
        assert_eq!(
            side(white_bg, Some((0, 0, 0))),
            Side::Dark,
            "the answer wins"
        );
        assert!(light(white_bg, None), "no answer: COLORFGBG");
        assert_eq!(side(black_bg, None), Side::Dark, "no answer: COLORFGBG");
        assert_eq!(side(&[], None), Side::Unknown, "neither");
        // Solarized Light's base3, GitHub's white, Solarized Dark's base03,
        // a mid gray either side of the middle.
        assert!(light(&[], Some((0xfd, 0xf6, 0xe3))));
        assert!(light(&[], Some((0xff, 0xff, 0xff))));
        assert!(!light(&[], Some((0x00, 0x2b, 0x36))));
        assert!(light(&[], Some((128, 128, 128))));
        assert!(!light(&[], Some((127, 127, 127))));
    }
}
