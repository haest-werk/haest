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
//! under the words that changed), the bar under the human's turn, and a
//! fainter one of it under a code block in the answer.
//! 24-bit where the terminal says it takes it (`COLORTERM`), else the
//! 256-color palette's; light under a light theme, or for the terminal's
//! own colors on a terminal whose background is light: as it answers when
//! queried (OSC 11, [`background`](mod@background)), else as `COLORFGBG`
//! says. One that says neither ([`Side::Unknown`]) gets the dark tints
//! and no code tint: a code block is drawn on no background there. On a
//! dark tint, code in the terminal's colors takes their bright half, which
//! reads on red and green where the dim half does not.
//!
//! haest draws in the palette [`set`] last installed ([`current`]): the
//! `theme` setting's once a terminal that shows color opens ([`install`]),
//! then `/theme`'s.

mod background;
mod derive;
mod mascot;
mod rgb;
mod terminal;
mod themes;

use std::{
    fmt,
    sync::{Arc, LazyLock, PoisonError, RwLock},
};

use syntect::highlighting::{self, Theme};

pub(crate) use self::mascot::Ink;
use self::terminal::Tints;
pub(crate) use self::{
    terminal::{Side, Terminal},
    themes::{
        DEFAULT, Ground, Listed, Source, find, grouped, install, list, load, slug, themes_dir,
    },
};
use crate::markdown::Color;

/// The roles and tints haest draws in, and the colors of code.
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
    pub(crate) bar: Bar,
    /// Under a code block's rows in the answer: the bar's tint, fainter.
    /// None for the terminal's own colors on a terminal that said neither
    /// light nor dark: a tint made for one side would be a slab across the
    /// answer on the other, where a block on no tint still reads (D78).
    pub(crate) code: Option<Color>,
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

/// The bar under the human's turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bar {
    /// Its background.
    pub(crate) on: Color,
    /// The text on it: the theme's own; None, the terminal's.
    pub(crate) text: Option<Color>,
}

/// The colors of code: a syntax theme, drawn as deep as the terminal
/// takes. A copy is cheap: a highlighter keeps the one its block started
/// in when `/theme` swaps the palette.
#[derive(Clone, Copy)]
pub(crate) struct Syntax {
    /// bat's, or a file of the human's kept for the run ([`load`]).
    theme: &'static Theme,
    /// 24-bit color shows; else a color of the theme's own is the
    /// 256-color palette's nearest.
    full: bool,
}

/// The `ansi` theme on a dark terminal that does not say it takes 24-bit
/// color: what haest draws in until a palette is [`set`], so in the tests,
/// and where nothing is drawn in color (`NO_COLOR`, `--json`, `--stdio`, a
/// pipe). Wherever haest draws in color (`Renderer::draws_color`: stderr,
/// the pane, or the answer on stdout), [`install`] first sets one on the
/// terminal as it says it is, whose side may be unknown.
impl Default for Palette {
    fn default() -> Self {
        Self::ansi(Terminal {
            full: false,
            side: Side::Dark,
        })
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
    /// gets the terminal's roles and tints, and colors only code; on a
    /// terminal that said neither light nor dark, the dark tints and no
    /// code tint.
    pub(crate) fn of(name: &str, theme: &'static Theme, terminal: Terminal) -> Self {
        let syntax = Syntax {
            theme,
            full: terminal.full,
        };
        if let Some(palette) = derive::derived(name, &syntax, terminal) {
            return palette;
        }
        let dark = !terminal.light();
        let tints = Tints::of(dark, terminal.full);
        let known = terminal.side != Side::Unknown;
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
            bar: Bar {
                on: tints.bar,
                text: None,
            },
            code: known.then(|| fainter(tints.bar, screen(dark), terminal.full)),
            dark,
            syntax,
        }
    }

    /// The theme's name, as `/theme` lists it.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// `fg`, a color of code on a changed line's tint: on a dark tint, one
    /// of the terminal's six colors (numbered 1 to 6) is its bright twin
    /// (`Indexed(9)` to `Indexed(14)`, the same colors as SGR 91 to 96),
    /// which reads there. A theme's own colors are drawn as they are.
    pub(crate) fn on_change(&self, fg: Color) -> Color {
        match fg.number() {
            Ok(n @ 1..=6) if self.dark => Color::Indexed(n + 8),
            _ => fg,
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
            .field("code", &self.code)
            .field("dark", &self.dark)
            .finish_non_exhaustive()
    }
}

impl Syntax {
    /// The syntax theme.
    pub(crate) fn theme(&self) -> &'static Theme {
        self.theme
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

/// How much nearer the background a code block's tint is than the bar's:
/// a code block is a part of the answer, the bar a turn of its own.
const FAINTER: f32 = 0.3;

/// A code block's tint: `bar`, the bar's, [`FAINTER`] of the way back to
/// `ground`, the background they are drawn on; as deep as the terminal
/// takes (`full`).
fn fainter(bar: Color, ground: rgb::Rgb, full: bool) -> Color {
    depth(rgb::blend(rgb::of(bar), ground, FAINTER), full)
}

/// The background the terminal's own tints are made for, black or white:
/// they assume no other (Claude Code's).
const fn screen(dark: bool) -> rgb::Rgb {
    if dark { (0, 0, 0) } else { (255, 255, 255) }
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
        side: Side::Dark,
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
pub(crate) fn set(palette: impl Into<Arc<Palette>>) {
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = palette.into();
}

#[cfg(test)]
mod tests;
