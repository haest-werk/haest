//! The mascot as the terminal draws it: every cell its two pixels, the
//! pick by date and draw.

use super::*;
use crate::{markdown::Color, palette};

const ALL: [Mascot; 3] = [Mascot::Horse, Mascot::Knight, Mascot::Trojan];

/// The two pixels a cell shows, top and bottom, each its color or none:
/// what a terminal draws for its glyph, foreground and background.
fn shown(cell: &Span) -> (Option<Color>, Option<Color>) {
    let Style { fg, bg, .. } = cell.style;
    match cell.text.as_str() {
        " " => (None, None),
        "▀" => (fg, bg),
        "▄" => {
            assert_eq!(bg, None, "▄ paints only its bottom half");
            (None, fg)
        }
        "█" => (fg, fg),
        other => panic!("not a half-block cell: {other:?}"),
    }
}

/// Each cell shows the color of the pixel above and of the one below
/// (none for none), and paints no background where its bottom pixel is
/// none: the knight's eye is the terminal's own background.
#[test]
fn every_cell_shows_its_two_pixels_colors() {
    for full in [true, false] {
        let palette = palette::Palette::ansi(palette::Terminal { full, light: false });
        for mascot in ALL {
            let pixels = mascot.pixels();
            let color = |y: usize, x: usize| {
                let pixel = *pixels.get(y)?.as_bytes().get(x)?;
                mascot.ink(pixel).map(|ink| palette.ink(ink))
            };
            let rows = mascot.rows(Some(&palette));
            assert_eq!(rows.len(), pixels.len().div_ceil(2), "{mascot:?}");
            for (y, row) in rows.iter().enumerate() {
                assert_eq!(row.width(), mascot.width(), "{mascot:?} row {y}");
                for (x, cell) in row.spans.iter().enumerate() {
                    let want = (color(2 * y, x), color(2 * y + 1, x));
                    assert_eq!(shown(cell), want, "{mascot:?} at {x},{y}");
                }
            }
        }
    }
}

/// Two cells checked by eye: the knight's eye, a hole over its accent;
/// the horse's mane over its coat at the withers.
#[test]
fn the_knights_eye_is_a_hole_and_the_mane_lies_on_the_coat() {
    let palette = palette::dark();
    let knight = Mascot::Knight.rows(Some(&palette));
    let eye = &knight[1].spans[5];
    assert_eq!(eye.text, "▄");
    assert_eq!(eye.style.fg, Some(palette.accent));
    assert_eq!(eye.style.bg, None);
    let horse = Mascot::Horse.rows(Some(&palette));
    let withers = &horse[2].spans[7];
    assert_eq!(withers.text, "▀");
    assert_eq!(withers.style.fg, Some(palette.ink(Ink::Mane)));
    assert_eq!(withers.style.bg, Some(palette.ink(Ink::Coat)));
}

/// With no colors, the mascot is its silhouette: no cell carries a
/// color, every pixel with ink shows but an eye or the open hatch.
#[test]
fn with_no_color_the_mascot_is_its_silhouette() {
    for mascot in ALL {
        let pixels = mascot.pixels();
        let solid = |y: usize, x: usize| {
            let pixel = pixels.get(y).and_then(|row| row.as_bytes().get(x));
            pixel
                .and_then(|&p| mascot.ink(p))
                .is_some_and(|ink| !matches!(ink, Ink::Eye | Ink::Hatch))
        };
        for (y, row) in mascot.rows(None).iter().enumerate() {
            for (x, cell) in row.spans.iter().enumerate() {
                assert_eq!(cell.style, Style::default(), "{mascot:?} at {x},{y}");
                let halves = match cell.text.as_str() {
                    " " => (false, false),
                    "▀" => (true, false),
                    "▄" => (false, true),
                    "█" => (true, true),
                    other => panic!("not a half-block cell: {other:?}"),
                };
                let want = (solid(2 * y, x), solid(2 * y + 1, x));
                assert_eq!(halves, want, "{mascot:?} at {x},{y}");
            }
        }
    }
}

/// On April 1st it is the Trojan horse, whatever the draw. Any other day,
/// one draw in a hundred is, and the rest are the horse and the knight,
/// half each.
#[test]
fn the_trojan_horse_comes_on_april_1st_and_one_start_in_a_hundred() {
    for draw in [0, 1, 2, 99, 12_345, u64::MAX] {
        assert_eq!(Mascot::pick(4, 1, draw), Mascot::Trojan);
    }
    for (month, day) in [(3, 31), (4, 2), (12, 5), (1, 4)] {
        let mut count = [0; 3];
        for draw in 0..10_000 {
            let picked = Mascot::pick(month, day, draw);
            count[ALL.iter().position(|&m| m == picked).unwrap()] += 1;
        }
        assert_eq!(count, [4_950, 4_950, 100], "{month}/{day}");
    }
}
