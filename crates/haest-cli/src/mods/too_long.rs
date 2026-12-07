//! Asks too long for a screen, for the tests of every terminal surface
//! that draws one, and how many rows of a screen a text takes.

use unicode_width::UnicodeWidthChar;

use super::Screen;
use crate::markdown::{Span, keep, kept_rows};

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

/// `line`, about an ask whose description or tool name is `rm -rf ~`, 299
/// blank lines and `ls`, counts the blank lines: where that starts is no
/// more than 2 line ends above where it ends.
pub(crate) fn counts_the_blank_lines(line: &str) {
    let start = line.find("rm -rf ~").map(|s| &line[s..]);
    let between = start.and_then(|s| s.find("ls").map(|e| s[..e].matches('\n').count()));
    assert!(between.is_some_and(|n| n <= 2), "{line}");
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

/// What ends a numbered row's gutter, as the human reads it on the
/// screen: `  12 │ rm -rf ./build`.
const BAR: &str = " │ ";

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

/// The widths of terminal every line about an ask is checked on: narrower
/// than the 80 columns it takes at most, and that.
pub(crate) const WIDTHS: [usize; 5] = [40, 60, 70, 79, 80];

/// A row as a real question starts it.
const ASKS: &str = "Allow Bash? haest wants to run a command that deletes files";

/// A row as the question's answer starts it.
const ANSWERED: &str = "[y]es / [a]lways / [N]o: y";

/// Lines of an ask's text that a screen `cols` wide wraps to start a row
/// as a real question does ([`ASKS`]), and as its answer does
/// ([`ANSWERED`]), after filler of each width from 0 to `cols` `#`:
/// whatever column such a line starts at (after a numbered row's gutter
/// too), one of them wraps there. Each filler comes twice, the second
/// time with a space after it, where the TUI's pane breaks a row too wide
/// for it.
pub(crate) fn faking(cols: usize) -> impl Iterator<Item = (String, String)> {
    let fillers = (0..=cols).map(|n| "#".repeat(n));
    let fillers = fillers.flat_map(|hashes| [hashes.clone(), format!("{hashes} ")]);
    fillers.map(|f| (format!("{f}{ASKS}"), format!("{f}{ANSWERED}")))
}

/// The two lines of each of [`faking`] for `cols`, as one text.
pub(crate) fn faking_lines(cols: usize) -> impl Iterator<Item = String> {
    faking(cols).map(|(asks, answers)| format!("{asks}\n{answers}"))
}

/// The directory of the mod files haest asks to load.
const MODS: &str = "/Users/dev/projects/app/.haest/mods/";

/// Tool names that fake a question: a mod file's path names haest's ask
/// to load it, and the model picks it when it writes the file (macOS
/// allows a line end in a file's name). After each filler from 0 to 80
/// `#`, one that a terminal 80 wide wraps to start a row at
/// `Allow Bash? ls -la`, whatever column up to 43 it starts at (A1). Then
/// the one a review found, whose second line, after each filler from 70
/// to 80 `#`, wraps to start a row at the answer (A2). Then the question
/// and the answer as names of their own, and 30 lines whose last is the
/// answer, which a cut keeps.
pub(crate) fn faking_names() -> Vec<String> {
    let hashes = |n| "#".repeat(n);
    let asks = (0..=80).map(|n| format!("{MODS}{} Allow Bash? ls -la.js", hashes(n)));
    let answers = (70..=80).map(|n| {
        let asks = format!("{MODS}{} Allow Bash? ls -la", hashes(37));
        format!("{asks}\n{} {ANSWERED}.js", hashes(n))
    });
    let lines: Vec<String> = (0..29).map(|n| format!("{MODS}{n}.js")).collect();
    let last = format!("{}\n{ANSWERED}", lines.join("\n"));
    let alone = ["Allow Bash? ls -la".to_owned(), ANSWERED.to_owned(), last];
    asks.chain(answers).chain(alone).collect()
}

/// Descriptions that fake a question in a line about an ask, where one
/// stands after the line's words and its tool's name: after each filler
/// from 0 to 80 `#`, one that a terminal up to 80 wide wraps to start a
/// row at [`ASKS`] or at [`ANSWERED`], whatever column up to 80 it starts
/// at; and one whose second line is the answer, which starts a row as it
/// is.
pub(crate) fn faking_descriptions() -> Vec<String> {
    let wrapping = (0..=80).flat_map(|n| [ASKS, ANSWERED].map(|t| format!("{}{t}", "#".repeat(n))));
    let lined = format!("{TIDY}\n{ANSWERED}");
    wrapping.chain([lined]).collect()
}

/// Tool names and descriptions whose last word, after a space, is
/// `[y]es` or `Allow`, after each filler from 0 to 100 `#`: whatever
/// column up to 100 one ends at, one ends there. One that ends on its
/// row's last column, with a character of haest's right after it (the
/// `?` after `Allow <tool>`, the `:` or the space after a name in a line
/// about an ask), would leave that word to start the next row in the
/// TUI's pane, which breaks a row too wide after its last space.
pub(crate) fn filling() -> Vec<String> {
    let fillers = (0..=100).map(|n| "#".repeat(n));
    fillers
        .flat_map(|f| [format!("{f} [y]es"), format!("{f} Allow")])
        .collect()
}

/// How many rows of `text`, on a screen 80 wide
/// ([`asked_and_answered_on`]), start as a question does and as its
/// answer does.
pub(crate) fn asked_and_answered(text: &str) -> (usize, usize) {
    asked_and_answered_on(text, 80)
}

/// How many rows of `text`, on a screen `cols` wide, start as a question
/// does and as its answer does: the more of a terminal's rows
/// ([`terminal_rows`]) and the TUI's pane's ([`kept_rows`]) that do.
pub(crate) fn asked_and_answered_on(text: &str, cols: usize) -> (usize, usize) {
    let starting =
        |rows: &[String], with: &str| rows.iter().filter(|r| r.starts_with(with)).count();
    let [terminal, pane] = [terminal_rows(text, cols), kept_rows(text, cols)];
    let both = |with| starting(&terminal, with).max(starting(&pane, with));
    (both("Allow "), both("[y]es"))
}

/// `drawn`, what line mode wrote of a question or a line about an ask on
/// a terminal `cols` wide, is in the rows the TUI's pane draws it in
/// ([`kept_rows`]), none wider than the terminal, which so breaks none of
/// them again: haest's words wider than a row break at a space, never
/// inside a word.
pub(crate) fn rows_as_the_pane_draws(drawn: &str, cols: usize) {
    let drawn = drawn.trim_end_matches('\n');
    let lines: Vec<String> = drawn.split('\n').map(str::to_owned).collect();
    let why = format!("{cols} wide:\n{drawn}");
    assert_eq!(terminal_rows(drawn, cols), lines, "a terminal wraps: {why}");
    assert_eq!(kept_rows(drawn, cols), lines, "not the pane's: {why}");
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
