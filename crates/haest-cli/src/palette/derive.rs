//! The palette of a theme with a background of its own, from its own
//! colors. Each role is the color of the theme's that reads most as the
//! role's hue (red for an error, green for success, yellow for a warning,
//! cyan for the accent, or the theme's own `accent`), among the colors its
//! rules give text that stand out from its background; a theme with none
//! there gets the terminal's own. A diff's rows are the theme's own
//! `markup.deleted` and `markup.inserted` backgrounds when it sets them on
//! its side of light and dark, else the error's and the success's color
//! mixed into its background; the bar under the human's turn is its text
//! mixed into its background, the text on it the theme's, and a code
//! block's tint that bar, fainter. A light theme so always gets light
//! tints, a dark one dark tints.
//!
//! On a terminal that takes no 24-bit color, each color is the
//! 256-color palette's nearest, but the tints, which are the 256-color
//! palette's own picks for the theme's side: the nearest of a faint tint
//! is a gray, which tells no removed line from an added one.

use syntect::{
    highlighting::{self, Highlighter},
    parsing::Scope,
};

use super::{
    Bar, Change, Palette, Syntax, Terminal, Tints, depth, fainter,
    rgb::{Rgb, blend, dark, hue, luminance},
    screen,
};
use crate::markdown::Color;

/// A role's hue: the one it reads as best, and the span of hues that still
/// read as it (`from` past `to` wraps through 0).
struct Hue {
    at: f32,
    from: f32,
    to: f32,
}

impl Hue {
    /// `c` reads as this hue: tinted, and in its span.
    fn holds(&self, c: Rgb) -> bool {
        let (h, chroma) = hue(c);
        let within = if self.from <= self.to {
            (self.from..self.to).contains(&h)
        } else {
            h >= self.from || h < self.to
        };
        chroma >= TINTED && within
    }
}

const RED: Hue = Hue {
    at: 0.0,
    from: 330.0,
    to: 20.0,
};
const YELLOW: Hue = Hue {
    at: 45.0,
    from: 20.0,
    to: 70.0,
};
const GREEN: Hue = Hue {
    at: 120.0,
    from: 60.0,
    to: 170.0,
};
const CYAN: Hue = Hue {
    at: 190.0,
    from: 170.0,
    to: 230.0,
};

/// How much a color must stand out from the background to carry a role:
/// in luminance, 0 to 1 (Solarized's red on its dark blue is 0.2).
const CONTRAST: f32 = 0.15;

/// How colorful a color must be to carry a role: its chroma, 0 to 1
/// (Nord's pale green is 0.2, a gray 0).
const CHROMA: f32 = 0.15;

/// What chroma is worth against hue in picking a role's color: a tenth
/// more of it makes up for 9 degrees further off (Catppuccin's red so wins
/// over its pinker maroon).
const PULL: f32 = 90.0;

/// The least chroma a color reads as a hue with at all: a faint tint's
/// (GitHub's removed row is 0.13), not a gray's, nor one a byte off gray.
const TINTED: f32 = 0.04;

/// How much of the role's color a diff's row takes, on a dark and on a
/// light background; the changed words take as much again of it.
const ROW: (f32, f32) = (0.25, 0.15);
const WORD: (f32, f32) = (0.3, 0.25);

/// How much of the theme's text the bar takes, on a dark and on a light
/// background.
const BAR: (f32, f32) = (0.15, 0.08);

/// The palette of `syntax`'s theme, named `name`, on `terminal`; None for
/// a theme with no background of its own, drawn in the terminal's colors.
pub(super) fn derived(name: &str, syntax: &Syntax, terminal: Terminal) -> Option<Palette> {
    let theme = syntax.theme();
    let bg = own(theme.settings.background)?;
    let dark = dark(bg);
    let fg = own(theme.settings.foreground).unwrap_or(if dark { WHITE } else { BLACK });
    let colors = colors(theme, bg);
    let pick =
        |hue: &Hue, named: Color| nearest(&colors, hue).map_or(named, |c| depth(c, terminal.full));
    let accent = own(theme.settings.accent)
        .filter(|&c| stands_out(c, bg))
        .map_or_else(|| pick(&CYAN, Color::Cyan), |c| depth(c, terminal.full));
    let styles = Highlighter::new(theme);
    let ground = Ground {
        bg,
        dark,
        styles: &styles,
        full: terminal.full,
    };
    let deep = Tints::of(dark, false);
    let removed = change(
        &REMOVED,
        nearest(&colors, &RED),
        &ground,
        (deep.removed, deep.removed_word),
    );
    let added = change(
        &ADDED,
        nearest(&colors, &GREEN),
        &ground,
        (deep.added, deep.added_word),
    );
    let (on, under) = if terminal.full {
        (rgb(toward(bg, fg, share(BAR, dark))), bg)
    } else {
        (deep.bar, screen(dark))
    };
    Some(Palette {
        name: name.to_owned(),
        accent,
        success: added.sign,
        error: removed.sign,
        warning: pick(&YELLOW, Color::Yellow),
        removed,
        added,
        bar: Bar {
            on,
            text: Some(depth(fg, terminal.full)),
        },
        code: Some(fainter(on, under, terminal.full)),
        dark,
        syntax: *syntax,
    })
}

/// Whether `theme` draws on a dark background of its own; None for one
/// with no background of its own, drawn in the terminal's colors.
pub(super) fn on_dark(theme: &highlighting::Theme) -> Option<bool> {
    own(theme.settings.background).map(dark)
}

const WHITE: Rgb = (255, 255, 255);
const BLACK: Rgb = (0, 0, 0);

/// What a theme's colors are drawn on: its background, which side of light
/// and dark that is, its rules, and whether the terminal takes 24 bits.
struct Ground<'a> {
    bg: Rgb,
    dark: bool,
    styles: &'a Highlighter<'a>,
    full: bool,
}

/// A side of a diff.
struct Side {
    /// The scope a theme sets the side's rows' background on.
    scope: &'static str,
    /// Its role in the terminal's own colors, where the theme has none.
    named: Color,
    /// What tints its rows where the theme has no color for its role.
    tint: Rgb,
    /// The hues a row the theme sets must read as (zenburn sets one gray
    /// under both sides).
    hue: &'static Hue,
}

const REMOVED: Side = Side {
    scope: "markup.deleted.diff",
    named: Color::Red,
    tint: (220, 50, 50),
    hue: &RED,
};
const ADDED: Side = Side {
    scope: "markup.inserted.diff",
    named: Color::Green,
    tint: (50, 180, 50),
    hue: &GREEN,
};

/// How `side` is drawn on `ground`, `role` the theme's color for it; with
/// no 24 bits, on `deep`, the 256-color palette's own (row, word) picks for
/// the theme's side of light and dark.
fn change(side: &Side, role: Option<Rgb>, ground: &Ground<'_>, deep: (Color, Color)) -> Change {
    let sign = role.map_or(side.named, |c| depth(c, ground.full));
    if !ground.full {
        let (row, word) = deep;
        return Change { sign, row, word };
    }
    let mixed = role.unwrap_or(side.tint);
    let row = background(ground.styles, side.scope)
        .filter(|&c| dark(c) == ground.dark && side.hue.holds(c))
        .unwrap_or_else(|| toward(ground.bg, mixed, share(ROW, ground.dark)));
    let word = toward(row, mixed, share(WORD, ground.dark));
    Change {
        sign,
        row: rgb(row),
        word: rgb(word),
    }
}

/// `from` with `share` of `to` mixed in, never past the middle of light
/// and dark: a tint stays on its background's side, whatever the color
/// mixed in (half as much of it, and half again, until it does).
fn toward(from: Rgb, to: Rgb, share: f32) -> Rgb {
    let side = dark(from);
    let mut share = share;
    for _ in 0..8 {
        let mixed = blend(from, to, share);
        if dark(mixed) == side {
            return mixed;
        }
        share /= 2.0;
    }
    from
}

/// The share for a dark background, or for a light one.
fn share(shares: (f32, f32), dark: bool) -> f32 {
    if dark { shares.0 } else { shares.1 }
}

fn rgb(c: Rgb) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

/// A color of the theme's own: set, and not one of bat's names for the
/// terminal's colors (alpha 0 or 1).
fn own(c: Option<highlighting::Color>) -> Option<Rgb> {
    c.filter(|c| c.a > 1).map(|c| (c.r, c.g, c.b))
}

/// `c` stands out from the background `bg` enough to carry a role.
fn stands_out(c: Rgb, bg: Rgb) -> bool {
    (luminance(c) - luminance(bg)).abs() >= CONTRAST
}

/// The colors the theme's rules give text that could carry a role: its
/// own, colorful enough, standing out from `bg`. Each once, in the
/// theme's order.
fn colors(theme: &highlighting::Theme, bg: Rgb) -> Vec<Rgb> {
    let mut out: Vec<Rgb> = Vec::new();
    let rules = theme
        .scopes
        .iter()
        .filter_map(|item| own(item.style.foreground));
    for c in rules {
        if hue(c).1 >= CHROMA && stands_out(c, bg) && !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// The color of `colors` that reads most as `hue`: in its span, the
/// nearest to it, a more colorful one counting as nearer (a dark green
/// that is almost black loses to a bright one a little off). None when
/// none is in its span.
fn nearest(colors: &[Rgb], hue: &Hue) -> Option<Rgb> {
    let score = |c: Rgb| {
        let (h, chroma) = self::hue(c);
        let off = (h - hue.at).abs();
        off.min(360.0 - off) - PULL * chroma
    };
    colors
        .iter()
        .copied()
        .filter(|&c| hue.holds(c))
        .min_by(|a, b| score(*a).total_cmp(&score(*b)))
}

/// The background the theme's rules give `scope` (`markup.deleted.diff`),
/// if one of its own.
fn background(styles: &Highlighter<'_>, scope: &str) -> Option<Rgb> {
    let scope = Scope::new(scope).ok()?;
    own(styles.style_mod_for_stack(&[scope]).background)
}
