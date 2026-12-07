use super::*;
use crate::markdown::{Span, keep};

/// The screen most of these tests draw on, and its columns.
const ON: Screen = Screen::SMALLEST;
const COLS: usize = ON.cols;

/// Screens of other sizes: one the security check used, and one too small
/// for anything but [`FEWEST`] rows.
const SCREENS: [Screen; 3] = [ON, Screen::new(100, 60), Screen::new(40, 10)];

/// The rows `text` takes on a screen `cols` wide, as [`shown`] measures
/// them.
fn rows(text: &str, cols: usize) -> usize {
    text.split('\n').map(|l| row_starts(l, cols).len()).sum()
}

/// The rows `line` takes in the TUI's pane `cols` wide, after the
/// [`INDENT`].
fn in_the_pane(line: &str, cols: usize) -> usize {
    let indented = format!("{}{line}", " ".repeat(INDENT));
    keep(&[Span::plain(indented)], cols).len()
}

/// Lines that wrap badly after a space: words just over half a row, a
/// one-letter word before each word that fills a row, a word wider than a
/// row after a short one, spaces that overflow a row, and wide characters.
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

/// No line takes more rows in the TUI's pane (`keep`, a row breaking after
/// the last space that fits) than [`row_starts`] counts, nor on a terminal
/// that breaks a row anywhere.
#[test]
fn rows_are_at_least_what_the_pane_and_a_terminal_take() {
    for line in wrapping_badly() {
        for cols in [COLS, 100, 40] {
            let pane = in_the_pane(&line, cols);
            let anywhere = (INDENT + line.chars().map(cells).sum::<usize>()).div_ceil(cols);
            let counted = row_starts(&line, cols).len();
            assert!(counted >= pane, "{counted} < {pane} in the pane: {line}");
            assert!(counted >= anywhere, "{counted} < {anywhere}: {line}");
        }
    }
}

/// What fits is drawn whole, as [`approval_preview`] draws it.
#[test]
fn what_fits_is_drawn_whole() {
    let text = format!("rm -rf ./build\n{}\nls\u{202e}", "\n".repeat(300));
    assert_eq!(shown(&text, ON.command(), ON), approval_preview(&text));
    let rows = vec!["x".repeat(COLS - INDENT); ON.command()].join("\n");
    assert_eq!(shown(&rows, ON.command(), ON), rows);
}

/// A line too long for the rows keeps its start and its end, and counts
/// every character it leaves out between them, on a line of its own.
#[test]
fn a_line_too_long_keeps_its_start_and_end_and_counts_the_rest() {
    let text = format!("rm -rf ~ #{} && ls", "x".repeat(9000));
    let drawn = shown(&text, ON.command(), ON);
    assert!(rows(&drawn, COLS) <= ON.command(), "{drawn}");
    let [start, count, end] = drawn.split('\n').collect::<Vec<_>>()[..] else {
        panic!("not a start, a count and an end: {drawn}");
    };
    assert!(start.starts_with("rm -rf ~ #x"), "{drawn}");
    assert!(end.ends_with("x && ls"), "{drawn}");
    let n = count
        .strip_prefix('⟨')
        .and_then(|c| c.strip_suffix(" more characters⟩"));
    let n: usize = n.expect("a count of characters").parse().unwrap();
    let kept = start.chars().count() + end.chars().count();
    assert_eq!(n + kept, text.chars().count(), "{drawn}");
}

/// Lines too many for the rows keep the first and the last ones whole, and
/// count the lines left out between them on a line of their own: 9 rows
/// on the smallest screen, 4 lines on either side of the count.
#[test]
fn lines_too_many_keep_the_first_and_last_and_count_the_rest() {
    let lines: Vec<String> = (0..400).map(|n| format!("echo {n}")).collect();
    let drawn = shown(&lines.join("\n"), ON.command(), ON);
    let count = ["⟨392 more lines⟩".to_owned()];
    assert_eq!(
        drawn,
        [&lines[..4], &count, &lines[396..]].concat().join("\n")
    );
}

/// A cut across line ends says how many it holds, so a start and an end
/// on either side of the count never read as one line.
#[test]
fn a_cut_across_line_ends_says_how_many() {
    let text = format!(
        "{}\n{}\n{}",
        "x".repeat(9000),
        "-".repeat(9),
        "y".repeat(9000)
    );
    let drawn = shown(&text, ON.command(), ON);
    assert!(rows(&drawn, COLS) <= ON.command(), "{drawn}");
    assert!(drawn.contains("x\n⟨"), "{drawn}");
    assert!(
        drawn.contains(" more characters, 2 line ends⟩\ny"),
        "{drawn}"
    );
}

/// A wide character takes two columns, an ambiguous one too (a CJK
/// terminal draws it so), and a mark `unicode-width` measures as none
/// takes one: a line of any of them still fits the rows, and so do the
/// lines that wrap badly after a space, on a screen of any size.
#[test]
fn every_line_fits_the_rows() {
    let marks = ['中', '×', '─', '\u{0bbe}', '\u{0301}'];
    let marked = marks.map(|c| format!("ls {}", c.to_string().repeat(9000)));
    for line in marked.into_iter().chain(wrapping_badly()) {
        for on in SCREENS {
            for budget in [NAME, BESIDE, on.command()] {
                let drawn = shown(&line, budget, on);
                let taken = rows(&drawn, on.cols);
                assert!(taken <= budget, "{taken} rows: {drawn}");
                let pane: usize = drawn.split('\n').map(|l| in_the_pane(l, on.cols)).sum();
                assert!(pane <= budget, "{pane} rows in the pane: {drawn}");
                assert!(drawn.starts_with(&line[..3]), "{drawn}");
            }
        }
    }
}

/// The question takes its rows from the screen: all but what is around
/// it, and never fewer than [`FEWEST`].
#[test]
fn the_command_takes_the_rows_the_screen_has_to_spare() {
    assert_eq!(Screen::SMALLEST.command(), 9);
    assert_eq!(Screen::new(100, 60).command(), 45);
    assert_eq!(Screen::new(40, 10).command(), FEWEST);
    assert_eq!(Screen::new(0, 0), Screen::SMALLEST);
}
