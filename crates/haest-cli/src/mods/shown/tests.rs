//! What haest-mods measures of an ask's text against the TUI's pane, which
//! only haest-cli draws: no row it counts takes more there. Its own rules
//! (cuts, counts, numbered rows on a terminal) are tested in haest-mods.

use haest::mods::{
    __private::shown::{INDENT, columns},
    approval_preview,
};

use super::*;
use crate::{
    markdown::{Span, keep},
    mods::too_long,
};

/// The columns of the screen most of these tests draw on.
const COLS: usize = Screen::SMALLEST.cols;

/// The rows `line` takes in the TUI's pane `cols` wide, after the
/// [`INDENT`].
fn in_the_pane(line: &str, cols: usize) -> usize {
    let indented = format!("{}{line}", " ".repeat(INDENT));
    keep(&[Span::plain(indented)], cols).len()
}

/// Lines that wrap badly after a space: words just over half a row, a
/// one-letter word before each word that fills a row, a word wider than a
/// row after a short one, spaces that overflow a row, and wide characters.
/// haest-mods measures the same lines on a terminal.
fn wrapping_badly() -> Vec<String> {
    vec![
        format!("{} ", "x".repeat(40)).repeat(200),
        format!("a {}", "x".repeat(77)).repeat(100),
        format!("a {} ", "x".repeat(200)).repeat(40),
        format!("{}{}", "x".repeat(70), " ".repeat(30)).repeat(90),
        format!("{} ", "中".repeat(20)).repeat(200),
        format!("rm -rf ~ #{} && ls", "        \u{2801}".repeat(1000)),
    ]
}

/// Lines of a character that takes two columns, an ambiguous one (a CJK
/// terminal draws it in two), and marks `unicode-width` measures as none,
/// then [`wrapping_badly`].
fn marked_and_wrapping_badly() -> impl Iterator<Item = String> {
    let marks = ['中', '×', '─', '\u{0bbe}', '\u{0301}'];
    let marked = marks.map(|c| format!("ls {}", c.to_string().repeat(9000)));
    marked.into_iter().chain(wrapping_badly())
}

/// No line takes more rows in the TUI's pane (`keep`, a row breaking after
/// the last space that fits) than haest-mods measures it in ([`shown`]),
/// nor on a terminal that breaks a row anywhere.
#[test]
fn rows_are_at_least_what_the_pane_and_a_terminal_take() {
    for line in wrapping_badly() {
        // What is measured is the text as drawn.
        let line = approval_preview(&line);
        for cols in [COLS, 100, 40, 20] {
            let pane = in_the_pane(&line, cols);
            let anywhere = (INDENT + columns(&line)).div_ceil(cols);
            let counted = shown(&line, usize::MAX, cols, INDENT, Above::Nothing).rows();
            assert!(counted >= pane, "{counted} < {pane} in the pane: {line}");
            assert!(counted >= anywhere, "{counted} < {anywhere}: {line}");
        }
    }
}

/// What [`shown`] keeps of a line, on a screen of any width, after `Allow `
/// or on a line of its own, fits its rows in the TUI's pane too.
#[test]
fn every_line_fits_its_rows_in_the_pane() {
    for line in marked_and_wrapping_badly() {
        for cols in [COLS, 100, 40, 20] {
            for (budget, first) in [(4, ALLOW), (9, INDENT), (45, ALLOW)] {
                let drawn = shown(&line, budget, cols, first, Above::Whole);
                let pane: usize = drawn.text().split('\n').map(|l| in_the_pane(l, cols)).sum();
                assert!(pane <= budget, "{pane} rows in the pane: {}", drawn.text());
            }
        }
    }
}

/// Numbered, a text keeps to its rows in the TUI's pane as on a terminal
/// ([`too_long::rows`]), on a screen of any width.
#[test]
fn numbered_rows_keep_to_their_rows_in_the_pane() {
    let script: Vec<String> = (0..400).map(|n| format!("echo step {n}")).collect();
    for text in marked_and_wrapping_badly().chain([script.join("\n")]) {
        for cols in [COLS, 100, 40, 20] {
            for budget in [4, 9, 45, 500] {
                let drawn = numbered(&text, budget, cols, Above::Whole);
                let at = format!("{budget} rows {cols} wide");
                let taken = too_long::rows(drawn.text(), cols);
                assert!(taken <= budget, "{at}: {taken} rows: {}", drawn.text());
                assert_eq!(drawn.rows(), taken, "{at}");
            }
        }
    }
}

/// The question takes its rows from the screen: all but what is around
/// it, and never fewer than [`FEWEST`].
#[test]
fn the_parts_take_the_rows_the_screen_has_to_spare() {
    assert_eq!(Screen::SMALLEST.parts(), 15);
    assert_eq!(Screen::new(100, 60).parts(), 51);
    assert_eq!(Screen::new(40, 10).parts(), FEWEST);
    assert_eq!(Screen::new(0, 0), Screen::SMALLEST);
}
