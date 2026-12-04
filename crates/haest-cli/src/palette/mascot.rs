//! The colors of haest's mascot in the banner (PLAN D87). The chestnut
//! horse and the Trojan horse keep their own, whatever the theme: a theme
//! has no chestnut to give. The knight is drawn in the theme's accent, its
//! mane in a darker shade of it, so it follows the theme.

use super::{
    Palette, depth,
    rgb::{blend, of},
};
use crate::markdown::Color;

/// A color the mascot is drawn in, named for what it paints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ink {
    /// The chestnut's coat.
    Coat,
    /// The chestnut's mane and tail.
    Mane,
    /// A horse's eye.
    Eye,
    /// The chestnut's nostril.
    Nostril,
    /// The chestnut's hooves.
    Hoof,
    /// The Trojan horse's planks.
    Wood,
    /// The seams between them.
    Seam,
    /// The hatch open in its side.
    Hatch,
    /// The helmet of the Greek peeking out of the hatch.
    Helmet,
    /// His helmet's crest.
    Crest,
    /// The platform the Trojan horse stands on.
    Platform,
    /// The platform's wheels.
    Wheel,
    /// The knight: the theme's accent.
    Accent,
    /// The knight's mane: a darker shade of the accent.
    Shade,
}

/// How much black the shade mixes into the accent. The knight as first
/// drawn (`#2a8296` under `#56c2d6`) is about a third darker; this is a
/// little more, so the shade still shows beside a terminal's own cyan,
/// whose real color haest can only guess.
const SHADE: f32 = 0.45;

impl Palette {
    /// `ink`, as deep as the terminal takes. The horses' own colors are
    /// 24-bit, else a pick from the 256-color palette, by eye where the
    /// nearest is off (the coat's nearest is a pink, the mane's a gray).
    pub(crate) fn ink(&self, ink: Ink) -> Color {
        let full = self.syntax.full;
        let (rgb, indexed) = match ink {
            Ink::Accent => return self.accent,
            Ink::Shade => return depth(blend(of(self.accent), (0, 0, 0), SHADE), full),
            Ink::Coat => ((0xbd, 0x6f, 0x33), 130),
            Ink::Mane => ((0x3d, 0x24, 0x16), 52),
            Ink::Eye => ((0x12, 0x0c, 0x08), 232),
            Ink::Nostril => ((0x5e, 0x33, 0x18), 94),
            Ink::Hoof => ((0x2a, 0x1a, 0x10), 234),
            Ink::Wood => ((0xb0, 0x7a, 0x3c), 137),
            Ink::Seam => ((0x7a, 0x4f, 0x24), 94),
            Ink::Hatch => ((0x2a, 0x18, 0x0a), 234),
            Ink::Helmet => ((0xd4, 0xa7, 0x2c), 178),
            Ink::Crest => ((0xd1, 0x20, 0x2f), 160),
            Ink::Platform => ((0x6b, 0x45, 0x22), 94),
            Ink::Wheel => ((0x3a, 0x3a, 0x3a), 237),
        };
        if full {
            Color::Rgb(rgb.0, rgb.1, rgb.2)
        } else {
            Color::Indexed(indexed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::{Side, Terminal, rgb::luminance};

    fn on(full: bool) -> Palette {
        let side = Side::Dark;
        Palette::ansi(Terminal { full, side })
    }

    /// The horses' colors are their own at either depth: 24-bit where the
    /// terminal takes it, the 256-color palette's where it does not.
    #[test]
    fn the_horses_colors_are_as_deep_as_the_terminal_takes() {
        for ink in [Ink::Coat, Ink::Mane, Ink::Wood, Ink::Crest] {
            assert!(matches!(on(true).ink(ink), Color::Rgb(..)), "{ink:?}");
            assert!(
                matches!(on(false).ink(ink), Color::Indexed(16..)),
                "{ink:?}"
            );
        }
    }

    /// The knight's body is the theme's accent, its mane a darker color
    /// of the same hue, as deep as the terminal takes: from the
    /// terminal's own cyan, a theme's 24-bit accent and its 256-color one.
    #[test]
    fn the_knights_mane_is_a_darker_shade_of_the_accent() {
        let mut accents = vec![on(true), on(false)];
        for (accent, full) in [
            (Color::Rgb(0x56, 0xc2, 0xd6), true),
            (Color::Indexed(80), false),
        ] {
            let mut p = on(full);
            p.accent = accent;
            accents.push(p);
        }
        for p in accents {
            assert_eq!(p.ink(Ink::Accent), p.accent);
            let shade = p.ink(Ink::Shade);
            let (body, mane) = (of(p.accent), of(shade));
            assert!(luminance(mane) < luminance(body) * 0.7, "{p:?}: {shade:?}");
            let hue = |c| crate::palette::rgb::hue(c).0;
            assert!((hue(mane) - hue(body)).abs() < 10.0, "{p:?}: {shade:?}");
            let full = matches!(shade, Color::Rgb(..));
            assert_eq!(full, p.syntax.full, "{p:?}: {shade:?}");
        }
    }
}
