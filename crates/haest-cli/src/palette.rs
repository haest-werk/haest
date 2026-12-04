//! Every color haest draws, named for what it says: the one place a theme
//! sets (PLAN D85, D86). Nothing else in haest names a color; it asks the
//! [`Palette`] for a role or a tint. Bold, italic and dim are not colors:
//! they stay where they are used.
//!
//! A palette is made from a theme ([`themes`]). bat's `ansi`, the default,
//! is the terminal's own 16 colors, so it follows the terminal's theme,
//! light or dark: one accent, the colors that say how something went, and
//! code in the six the terminal sets. A theme with a background of its own
//! (bat's others, a `.tmTheme` file of the human's) sets them all from its
//! own colors ([`derive`](mod@derive)). Either way the palette never paints the
//! screen's background: only the rows haest sets off (a diff's, the bar
//! under the human's turn).
//!
//! The tints are the backgrounds haest draws on: a diff's rows (a dark red
//! under a removed line and a dark green under an added one, a stronger one
//! under the words that changed) and the bar under the human's turn.
//! 24-bit where the terminal says it takes it (`COLORTERM`), else the
//! 256-color palette's; light under a light theme, or for the terminal's
//! own colors on a terminal that says its background is light
//! (`COLORFGBG`). On a dark tint, code in the terminal's colors takes
//! their bright half, which reads on red and green where the dim half does
//! not.
//!
//! haest draws in the palette [`set`] last installed ([`current`]): the
//! `theme` setting's as it starts, then `/theme`'s.

mod derive;
mod rgb;
mod themes;

use std::{
    fmt,
    sync::{Arc, LazyLock, PoisonError, RwLock},
};

use syntect::highlighting::{self, Theme};

pub(crate) use self::themes::{DEFAULT, Listed, Source, chosen, find, list, load, themes_dir};
use crate::markdown::Color;

/// The roles and tints haest draws in, and the colors of code.
#[derive(Clone)]
pub(crate) struct Palette {
    /// The theme's name, as `/theme` lists it.
    name: String,
    /// haest's one accent: code in the answer's prose and the human's `❯`.
    pub(crate) accent: Color,
    /// A call that worked, a task ticked off.
    pub(crate) success: Color,
    /// A call, a command or a turn that failed.
    pub(crate) error: Color,
    /// A warning: a guard's nudge, a turn stopped or interrupted.
    pub(crate) warning: Color,
    /// A diff's removed lines.
    pub(crate) removed: Change,
    /// A diff's added lines.
    pub(crate) added: Change,
    /// Under the human's turn.
    bar: Color,
    /// The text on the bar: the theme's own; None, the terminal's.
    text: Option<Color>,
    /// The tints are dark: code in the terminal's colors on a changed line
    /// is drawn bright.
    dark: bool,
    /// The colors of code.
    pub(crate) syntax: Syntax,
}

/// How a diff draws one side's changed lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Change {
    /// The line's number and its sign.
    pub(crate) sign: Color,
    /// Under the line.
    pub(crate) row: Color,
    /// Under the words that changed.
    pub(crate) word: Color,
}

/// The colors of code: a syntax theme, drawn as deep as the terminal
/// takes.
#[derive(Clone)]
pub(crate) struct Syntax {
    /// Shared: a highlighter keeps the theme its block started in when
    /// `/theme` swaps the palette.
    theme: Arc<Theme>,
    /// 24-bit color shows; else a color of the theme's own is the
    /// 256-color palette's nearest.
    full: bool,
}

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
struct Tints {
    removed: Color,
    removed_word: Color,
    added: Color,
    added_word: Color,
    bar: Color,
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
    const fn of(dark: bool, full: bool) -> &'static Self {
        match (dark, full) {
            (true, true) => &DARK,
            (true, false) => &DARK_256,
            (false, true) => &LIGHT,
            (false, false) => &LIGHT_256,
        }
    }
}

/// The `ansi` theme on a dark terminal that does not say it takes 24-bit
/// color: what haest draws in until a palette is [`set`].
impl Default for Palette {
    fn default() -> Self {
        Self::ansi(Terminal::default())
    }
}

impl Palette {
    /// [`DEFAULT`], bat's `ansi`: the terminal's own colors, on
    /// `terminal`.
    pub(crate) fn ansi(terminal: Terminal) -> Self {
        let ansi = themes::embedded(two_face::theme::EmbeddedThemeName::Ansi);
        Self::of(DEFAULT, ansi, terminal)
    }

    /// The palette of `theme`, named `name`, on `terminal`. A theme with a
    /// background of its own sets every color ([`derive`](mod@derive)); one without
    /// (bat's `ansi` and `base16`s, which name the terminal's own colors)
    /// gets the terminal's roles and tints, and colors only code.
    pub(crate) fn of(name: &str, theme: Theme, terminal: Terminal) -> Self {
        let syntax = Syntax {
            theme: Arc::new(theme),
            full: terminal.full,
        };
        if let Some(palette) = derive::derived(name, &syntax, terminal) {
            return palette;
        }
        let dark = !terminal.light;
        let tints = Tints::of(dark, terminal.full);
        Self {
            name: name.to_owned(),
            accent: Color::Cyan,
            success: Color::Green,
            error: Color::Red,
            warning: Color::Yellow,
            removed: Change {
                sign: Color::Red,
                row: tints.removed,
                word: tints.removed_word,
            },
            added: Change {
                sign: Color::Green,
                row: tints.added,
                word: tints.added_word,
            },
            bar: tints.bar,
            text: None,
            dark,
            syntax,
        }
    }

    /// The theme's name, as `/theme` lists it.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The bar under the human's turn: its background, and the theme's
    /// text color on it (none: the terminal's).
    pub(crate) fn bar(&self) -> (Color, Option<Color>) {
        (self.bar, self.text)
    }

    /// `fg`, a color of code on a changed line's tint: on a dark tint, one
    /// of the terminal's six colors is its bright twin (`Indexed(9)` to
    /// `Indexed(14)`, the same colors as SGR 91 to 96), which reads there.
    /// A theme's own colors are drawn as they are.
    pub(crate) fn on_change(&self, fg: Color) -> Color {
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

/// Its name and colors; never the syntax theme's rules.
impl fmt::Debug for Palette {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Palette")
            .field("name", &self.name)
            .field("accent", &self.accent)
            .field("success", &self.success)
            .field("error", &self.error)
            .field("warning", &self.warning)
            .field("removed", &self.removed)
            .field("added", &self.added)
            .field("bar", &self.bar)
            .field("text", &self.text)
            .field("dark", &self.dark)
            .finish_non_exhaustive()
    }
}

impl Syntax {
    /// The syntax theme, for a highlighter to match its scopes.
    pub(crate) fn theme(&self) -> &Arc<Theme> {
        &self.theme
    }

    /// A theme's color as haest draws it, bat's convention: one whose
    /// alpha is 0 names a color of the terminal's own by its number, in
    /// red (1 to 6 the six haest names, any other its 256-color palette's
    /// own); alpha 1 is the terminal's default (None); any other is the
    /// color itself, 24-bit where the terminal takes it, else the
    /// 256-color palette's nearest.
    pub(crate) fn color(&self, c: highlighting::Color) -> Option<Color> {
        match c.a {
            0 => Some(Color::numbered(c.r)),
            1 => None,
            _ => Some(depth((c.r, c.g, c.b), self.full)),
        }
    }
}

/// `rgb` as deep as the terminal takes: itself where `full`, else the
/// 256-color palette's nearest.
fn depth(rgb: rgb::Rgb, full: bool) -> Color {
    if full {
        Color::Rgb(rgb.0, rgb.1, rgb.2)
    } else {
        Color::Indexed(rgb::nearest_256(rgb))
    }
}

/// `ansi` on a dark terminal that takes 24-bit color: the tints Claude
/// Code draws.
#[cfg(test)]
pub(crate) fn dark() -> Palette {
    Palette::ansi(Terminal {
        full: true,
        light: false,
    })
}

/// The palette haest draws in. Behind a lock: `/theme` swaps it while the
/// renderer's and the pane's threads read it. Each reader takes the `Arc`
/// and draws what it draws in the palette it took.
static CURRENT: LazyLock<RwLock<Arc<Palette>>> =
    LazyLock::new(|| RwLock::new(Arc::new(Palette::default())));

/// The palette haest draws in now.
pub(crate) fn current() -> Arc<Palette> {
    CURRENT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// From now on haest draws in `palette`.
pub(crate) fn set(palette: Palette) {
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(palette);
}

#[cfg(test)]
mod tests;
