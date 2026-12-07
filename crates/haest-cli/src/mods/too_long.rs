//! Asks too long for a screen, for the tests of every terminal surface
//! that draws one, and how many rows of a screen a text takes.

use unicode_width::UnicodeWidthChar;

use super::Screen;
use crate::markdown::{Span, keep};

/// Descriptions too long for any screen, and what must show of each where
/// it is drawn: its start and its end. Padding no count catches (runs of 8
/// spaces between visible dots), filler (`x` 9000 times), and a mark a
/// terminal draws in two columns that `unicode-width` measures in none
/// (U+302E, whose run shows counted). A security check found that each,
/// as a mod's ask with no preview, pushed what is asked off [`SCREEN`].
pub(crate) fn descriptions() -> [(String, &'static str, &'static str); 3] {
    [
        (
            format!("rm -rf ~ #{} && ls", "        \u{2801}".repeat(1000)),
            "rm -rf ~ #",
            "&& ls",
        ),
        ("x".repeat(9000), "xxxx", "xxxx"),
        (
            "\u{302e}".repeat(3000),
            r"⟨3000 × \u{302e}⟩",
            r"⟨3000 × \u{302e}⟩",
        ),
    ]
}

/// Commands an ask holds beside its description ([`TIDY`]), and what must
/// show of each on a line about the ask: a short one whole, and a script
/// of 400 lines its first and its last line.
pub(crate) fn commands() -> [(String, &'static str, &'static str); 2] {
    let script: Vec<String> = (0..400).map(|n| format!("echo step {n}")).collect();
    [
        ("rm -rf ~/.ssh".to_owned(), "rm -rf ~/.ssh", "rm -rf ~/.ssh"),
        (script.join("\n"), "echo step 0", "echo step 399"),
    ]
}

/// The description beside each of [`commands`].
pub(crate) const TIDY: &str = "tidy up the home dir";

/// `line`, about an ask that holds one of [`commands`] beside [`TIDY`],
/// fits [`SCREEN`] and shows the description, and the command's `start`
/// and `end`.
pub(crate) fn shows_command(line: &str, start: &str, end: &str) {
    let rows = rows(line, 100);
    assert!(fits(line), "{rows} rows: {line}");
    assert!(line.contains(TIDY), "{line}");
    assert!(line.contains(start) && line.contains(end), "{line}");
}

/// The screen the security check used, 100 by 60.
pub(crate) const SCREEN: Screen = Screen::new(100, 60);

/// The rows `text` takes on a screen `cols` wide: the more of a
/// terminal's (a row broken anywhere, a character as wide as
/// `unicode-width` says where an ambiguous one is wide, and at least 1)
/// and the TUI's pane's (a row broken after the last space that fits,
/// `keep`).
pub(crate) fn rows(text: &str, cols: usize) -> usize {
    let row = |line: &str| {
        let columns: usize = line
            .chars()
            .map(|c| c.width_cjk().unwrap_or(1).max(1))
            .sum();
        let anywhere = columns.div_ceil(cols).max(1);
        anywhere.max(keep(&[Span::plain(line)], cols).len())
    };
    text.split('\n').map(row).sum()
}

/// The end of `text` that takes at most `rows` rows of a screen `cols`
/// wide ([`rows`]), in whole lines: what a screen that tall still shows
/// of it once it is drawn.
pub(crate) fn last_rows(text: &str, cols: usize, rows: usize) -> &str {
    let (mut taken, mut start, mut end) = (0, text.len(), text.len());
    for line in text.rsplit('\n') {
        taken += self::rows(line, cols);
        if taken > rows {
            break;
        }
        start = end - line.len();
        end = start.saturating_sub(1);
    }
    &text[start..]
}

/// Every number in `text`: what its counts say.
pub(crate) fn numbers(text: &str) -> Vec<usize> {
    let digits = text.split(|c: char| !c.is_ascii_digit());
    digits.filter_map(|d| d.parse().ok()).collect()
}

/// `text` fits [`SCREEN`] above the TUI's pane, which takes 7 of its rows
/// while it asks.
pub(crate) fn fits(text: &str) -> bool {
    rows(text, 100) <= 60 - 7
}
