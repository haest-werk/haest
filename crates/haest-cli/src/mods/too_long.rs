//! Asks too long for a screen, for the tests of every terminal surface
//! that draws one, and how many rows of a screen a text takes.

use haest::mods::__private::shown::BAR;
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

/// The rows a terminal `cols` wide draws `text` in, breaking a row
/// anywhere, each character as wide as [`rows`] measures it.
pub(crate) fn terminal_rows(text: &str, cols: usize) -> Vec<String> {
    let mut rows = Vec::new();
    for line in text.split('\n') {
        let (mut row, mut taken) = (String::new(), 0);
        for c in line.chars() {
            let w = c.width_cjk().unwrap_or(1).max(1);
            if taken + w > cols {
                rows.push(std::mem::take(&mut row));
                taken = 0;
            }
            row.push(c);
            taken += w;
        }
        rows.push(row);
    }
    rows
}

/// The numbered rows in `text` ([`BAR`]), in order: each line's number
/// and its text, the rows that go on a line ([`BAR`] after no number)
/// joined to it. A row with no [`BAR`] (a heading, a count) is no line.
pub(crate) fn numbered_lines(text: &str) -> Vec<(usize, String)> {
    let mut lines: Vec<(usize, String)> = Vec::new();
    for row in text.split('\n') {
        let Some((gutter, said)) = row.split_once(BAR) else {
            continue;
        };
        match (gutter.trim().parse(), lines.last_mut()) {
            (Ok(n), _) => lines.push((n, said.to_owned())),
            (Err(_), Some((_, line))) if gutter.trim().is_empty() => line.push_str(said),
            _ => {}
        }
    }
    lines
}

/// Lines of an ask's text that a terminal 80 wide wraps to start a row as
/// a real question does (`Allow Bash? …`), and as its answer does
/// (`[y]es / [a]lways / [N]o: y`), after filler of each width from 70 to
/// 80 `#`: whatever column up to 10 such a line starts at, one of them
/// wraps there.
pub(crate) fn faking() -> impl Iterator<Item = (String, String)> {
    (70..=80).map(|n| {
        let hashes = "#".repeat(n);
        (
            format!("{hashes}Allow Bash? haest wants to run a command that deletes files"),
            format!("{hashes}[y]es / [a]lways / [N]o: y"),
        )
    })
}

/// The two lines of each of [`faking`], as one text.
pub(crate) fn faking_lines() -> impl Iterator<Item = String> {
    faking().map(|(asks, answers)| format!("{asks}\n{answers}"))
}

/// How many rows of `text`, on a terminal 80 wide ([`terminal_rows`]),
/// start as a question does and as its answer does.
pub(crate) fn asked_and_answered(text: &str) -> (usize, usize) {
    let rows = terminal_rows(text, 80);
    let starting = |with: &str| rows.iter().filter(|r| r.starts_with(with)).count();
    (starting("Allow "), starting("[y]es"))
}

/// The lines of the copy drawn whole above what fits in question `q`:
/// its numbered lines up to where the numbers start again.
pub(crate) fn whole_copy(q: &str) -> Vec<(usize, String)> {
    let lines = numbered_lines(q);
    let restart = lines.windows(2).position(|w| w[1].0 <= w[0].0);
    let end = restart.map_or(lines.len(), |at| at + 1);
    lines[..end].to_vec()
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
