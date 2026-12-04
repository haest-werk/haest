//! haest's mascot, left of the banner's text (PLAN D87): a chestnut horse
//! or a chess knight, one or the other at random each start; the Trojan
//! horse every April 1st and on about one start in a hundred.
//!
//! Each is a grid of pixels, a character each (`.` none), and two pixel
//! rows make one row of the terminal: `▀` drawn in the top pixel's color
//! on the bottom one's, `▄` or `█` where only the bottom one or both are
//! that color. Where a pixel is none, nothing is painted: the terminal's
//! own background shows (the knight's eye).

use std::hash::{BuildHasher, Hasher};

use chrono::Datelike;

use crate::{
    markdown::{Line, Span, Style},
    palette::{Ink, Palette},
};

/// Which mascot the banner draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mascot {
    /// The chestnut horse: haest is Swedish for horse (häst).
    Horse,
    /// The chess knight, in the theme's accent.
    Knight,
    /// The Trojan horse, a Greek in its hatch: the easter egg.
    Trojan,
}

/// The chestnut, side on: 15 by 10 pixels, 15 columns by 5 rows.
const HORSE: [&str; 10] = [
    ".........b.b...",
    "........mbbbb..",
    ".......mmbbebb.",
    ".......mbbbbbbb",
    ".......mbbb..bn",
    ".mbbbbbbbbb....",
    "mmbbbbbbbbb....",
    "m.bbbbbbbbb....",
    "..b.b...b.b....",
    "..h.h...h.h....",
];

/// The knight: 11 by 11 pixels, 11 columns by 6 rows. Its eye (`e`) is a
/// hole.
const KNIGHT: [&str; 11] = [
    "....a.a....",
    "...maaaa...",
    "..mmaeaaa..",
    "..mmaaaaaa.",
    ".mmmaaaaaaa",
    ".mmaaa..aa.",
    ".mmaaaa....",
    "..maaaaa...",
    "..aaaaaaa..",
    ".aaaaaaaaa.",
    ".mmmmmmmmm.",
];

/// The Trojan horse on its wheels: 18 by 14 pixels, 18 columns by 7 rows.
const TROJAN: [&str; 14] = [
    "............w.w...",
    "...........wwwwww.",
    "...........wwewwww",
    "...........wwww.ww",
    "..w........WWWW...",
    "..wwwwwwwwwwwww...",
    "..WWWWWdcdWWWWW...",
    "..wwwwwdsdwwwww...",
    "..WWWWWWWWWWWWW...",
    "...ww........ww...",
    "...WW........WW...",
    "...ww........ww...",
    ".pppppppppppppppp.",
    "..kk..kk..kk..kk..",
];

impl Mascot {
    /// The mascot of a start on the local date `month`/`day`, `draw` a
    /// random number: the Trojan horse on April 1st and on one draw in a
    /// hundred, else the horse or the knight, one draw in two each.
    fn pick(month: u32, day: u32, draw: u64) -> Self {
        if (month, day) == (4, 1) || draw % 100 == 0 {
            Self::Trojan
        } else if draw / 100 % 2 == 0 {
            Self::Horse
        } else {
            Self::Knight
        }
    }

    /// The mascot of this start: today's local date, and a fresh draw.
    pub(crate) fn now() -> Self {
        let today = chrono::Local::now().date_naive();
        Self::pick(today.month(), today.day(), draw())
    }

    /// Its columns on the screen.
    pub(super) fn width(self) -> usize {
        self.pixels()[0].len()
    }

    /// Its rows on the screen, in `palette`'s colors; with none, its
    /// silhouette in the terminal's own foreground (`NO_COLOR`), a horse's
    /// eye and the Trojan horse's hatch a hole in it.
    pub(super) fn rows(self, palette: Option<&Palette>) -> Vec<Line> {
        let look = |pixel: u8| -> Option<Style> {
            let ink = self.ink(pixel)?;
            match palette {
                Some(palette) => Some(Style::fg(palette.ink(ink))),
                None => (!matches!(ink, Ink::Eye | Ink::Hatch)).then_some(Style::default()),
            }
        };
        self.pixels()
            .chunks(2)
            .map(|pair| {
                let top = pair[0].bytes();
                let bottom = pair.get(1).map_or(&[][..], |row| row.as_bytes());
                let cells = top.enumerate().map(|(x, pixel)| {
                    let under = bottom.get(x).and_then(|&p| look(p));
                    cell(look(pixel), under)
                });
                Line::from(cells.collect::<Vec<_>>())
            })
            .collect()
    }

    fn pixels(self) -> &'static [&'static str] {
        match self {
            Self::Horse => &HORSE,
            Self::Knight => &KNIGHT,
            Self::Trojan => &TROJAN,
        }
    }

    /// What `pixel` is drawn in; None where nothing is.
    fn ink(self, pixel: u8) -> Option<Ink> {
        Some(match (self, pixel) {
            (Self::Horse, b'b') => Ink::Coat,
            (Self::Horse, b'm') => Ink::Mane,
            (Self::Horse | Self::Trojan, b'e') => Ink::Eye,
            (Self::Horse, b'n') => Ink::Nostril,
            (Self::Horse, b'h') => Ink::Hoof,
            (Self::Knight, b'a') => Ink::Accent,
            (Self::Knight, b'm') => Ink::Shade,
            (Self::Trojan, b'w') => Ink::Wood,
            (Self::Trojan, b'W') => Ink::Seam,
            (Self::Trojan, b'd') => Ink::Hatch,
            (Self::Trojan, b's') => Ink::Helmet,
            (Self::Trojan, b'c') => Ink::Crest,
            (Self::Trojan, b'p') => Ink::Platform,
            (Self::Trojan, b'k') => Ink::Wheel,
            _ => return None,
        })
    }
}

/// One cell: a `top` pixel over a `bottom` one, each drawn as its style
/// says, or not at all (None).
fn cell(top: Option<Style>, bottom: Option<Style>) -> Span {
    let (glyph, style) = match (top, bottom) {
        (None, None) => (" ", Style::default()),
        (Some(top), None) => ("▀", top),
        (None, Some(bottom)) => ("▄", bottom),
        (Some(top), Some(bottom)) if top == bottom => ("█", top),
        (Some(top), Some(bottom)) => (
            "▀",
            Style {
                bg: bottom.fg,
                ..top
            },
        ),
    };
    Span::styled(glyph, style)
}

/// A random number, fresh each run: the hash of nothing under std's
/// random hash keys, which are new for each process. One draw a start
/// needs no generator of its own.
fn draw() -> u64 {
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

#[cfg(test)]
mod tests;
