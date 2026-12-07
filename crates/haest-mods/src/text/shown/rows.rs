//! How many rows of a screen an ask's text takes, and where they start
//! ([`row_starts`]): what [`super::shown`] cuts by.

use unicode_width::UnicodeWidthChar;

/// The columns before each line of an ask but its first where it is drawn:
/// the question indents every line but the first by 2. A row may break
/// after them, so a word too long for the rest of the row starts the next.
pub const INDENT: usize = 2;

/// The columns `c` takes: what `unicode-width` gives it where an ambiguous
/// one is wide (a CJK terminal draws it in 2), and at least 1 (a mark it
/// measures as none draws in one where it has nothing to draw on).
#[must_use]
fn cells(c: char) -> usize {
    c.width_cjk().map_or(1, |w| w.clamp(1, 2))
}

/// The columns `text`, one row of it, takes: each character's as
/// `unicode-width` gives it where an ambiguous one is wide (a CJK
/// terminal draws it in 2), and at least 1 (a mark it measures as none
/// draws in one where it has nothing to draw on).
#[must_use]
pub fn columns(text: &str) -> usize {
    text.chars().map(cells).sum()
}

/// Where each row of `line` starts, as byte offsets, the first at 0: rows
/// of `cols` columns ([`cells`]), the first after `first` columns, that
/// break after the last space that fits, or inside a word wider than a
/// row, as the TUI's pane breaks text (`markdown::keep`, which measures no
/// character wider). A space takes its column wherever it falls, a row's
/// first one too, as on a terminal that breaks a row anywhere, so neither
/// takes more rows: the pane lets go of a space that would start a row,
/// and a break after a row's first space would leave a row of nothing.
/// A first word too long for the first row, after columns before it,
/// leaves it empty: its start is 0 twice. With none before it, it fills
/// the row. A prefix of the rows is how the text up to their end is
/// drawn: [`super::shown`] cuts only where a row starts.
#[must_use]
pub(super) fn row_starts(line: &str, cols: usize, first: usize) -> Vec<usize> {
    let mut starts = vec![0];
    // Columns used, and where the row may break: right after its last
    // space (the columns before the line's, if any, to start with), with
    // the columns up to there.
    let (mut col, mut space) = (first, (first > 0).then_some((0, first)));
    for (i, c) in line.char_indices() {
        let w = cells(c);
        if col > 0 && col + w > cols {
            match space.take() {
                // The word after the row's last space starts the next.
                Some((at, upto)) if at < i => {
                    starts.push(at);
                    col -= upto;
                }
                _ => {
                    starts.push(i);
                    col = 0;
                }
            }
            // A word wider than a row breaks inside it too.
            if col + w > cols {
                starts.push(i);
                col = 0;
            }
        }
        col += w;
        if c == ' ' && col > w {
            space = Some((i + 1, col));
        }
    }
    starts
}

/// The first row of `text` holds none of it: its first word does not fit
/// after the `first` columns before it, and starts the next row.
pub(super) fn first_row_empty(text: &str, cols: usize, first: usize) -> bool {
    let line = text.split('\n').next().unwrap_or_default();
    row_starts(line, cols, first).get(1) == Some(&0)
}

/// The rows `text` takes `cols` wide, its first line after `first`
/// columns and every other after `rest` (the [`INDENT`] in a question,
/// none after a numbered row's gutter).
#[must_use]
pub(super) fn drawn_rows(text: &str, cols: usize, first: usize, rest: usize) -> usize {
    let at = |n: usize| if n == 0 { first } else { rest };
    let rows = text.split('\n').enumerate();
    rows.map(|(n, line)| row_starts(line, cols, at(n)).len())
        .sum()
}

/// Where the first `rows` rows of `text` end, as a byte offset: at the end
/// of a line, or where a row of a longer one starts. Its first line is
/// after `first` columns, every other after `rest`, as [`drawn_rows`]
/// measures them.
pub(super) fn head_end(text: &str, rows: usize, cols: usize, first: usize, rest: usize) -> usize {
    let (mut left, mut at) = (rows, 0_usize);
    for (n, line) in text.split('\n').enumerate() {
        if left == 0 {
            return at.saturating_sub(1);
        }
        let starts = row_starts(line, cols, if n == 0 { first } else { rest });
        if let Some(&row) = starts.get(left) {
            // A space that did not fit the last row would start one more.
            let end = at + line[..row].trim_end_matches(' ').len();
            // Nothing of the line fits: the head ends with the line before.
            return if end == at { at.saturating_sub(1) } else { end };
        }
        left -= starts.len();
        at += line.len() + 1;
    }
    text.len()
}

/// Where the last `rows` rows of `text` start, as a byte offset: at the
/// start of a line, or within a longer one, where the most of its end
/// that fits the rows left starts. That end is drawn on a line of its own,
/// after the count, its first row after `first` columns as every line's
/// is, so it is measured so.
pub(super) fn tail_start(text: &str, rows: usize, cols: usize, first: usize) -> usize {
    let (mut left, mut end) = (rows, text.len());
    for line in text.rsplit('\n') {
        let start = end - line.len();
        if left == 0 {
            return (end + 1).min(text.len());
        }
        let starts = row_starts(line, cols, first);
        if starts.len() > left {
            let mut from = starts[starts.len() - left];
            while row_starts(&line[from..], cols, first).len() > left {
                from += line[from..].chars().next().map_or(1, char::len_utf8);
            }
            return start + from;
        }
        left -= starts.len();
        end = start.saturating_sub(1);
    }
    0
}
