//! A part of an ask as the question numbers it ([`numbered`]): haest
//! wraps each of its rows itself, after a gutter that holds the number of
//! the line the row is on, so no text an ask holds starts a row. Only
//! haest's own words (a heading, `Allow`, a count) do.

use std::fmt::Write as _;

use haest::mods::approval_preview;

use super::{
    BAR, Part,
    count::{Above, Left, count},
    rows::{INDENT, cells, drawn_rows, head_end, row_starts, tail_start},
};

/// The gutter before each row of a numbered text: the indent, a line's
/// number right-aligned (blank on a row that goes on a line), then
/// [`BAR`]. And the columns that leave for the text.
struct Gutter {
    digits: usize,
    wide: usize,
}

impl Gutter {
    /// The gutter of `text`'s rows on a screen `cols` wide, as wide as
    /// its last line's number. A screen too narrow for it and 2 columns of
    /// text gets 2 columns anyway, and wraps them.
    fn of(text: &str, cols: usize) -> Self {
        let digits = (text.matches('\n').count() + 1).to_string().len();
        let gutter = INDENT + digits + BAR.chars().map(cells).sum::<usize>();
        Self {
            digits,
            wide: cols.saturating_sub(gutter).max(2),
        }
    }

    /// The rows `text` takes, each after the gutter.
    fn rows(&self, text: &str) -> usize {
        drawn_rows(text, self.wide, 0, 0)
    }

    /// `text` in rows after the gutter, the first row of each line
    /// numbered, counting from `first`.
    fn drawn(&self, text: &str, first: usize) -> String {
        let (mut out, digits) = (String::new(), self.digits);
        for (n, line) in text.split('\n').enumerate() {
            let starts = row_starts(line, self.wide, 0);
            for (r, &at) in starts.iter().enumerate() {
                let end = starts.get(r + 1).copied().unwrap_or(line.len());
                if !out.is_empty() {
                    out.push('\n');
                }
                let number = if r == 0 {
                    (first + n).to_string()
                } else {
                    String::new()
                };
                let _ = write!(out, "{:indent$}{number:>digits$}{BAR}", "", indent = INDENT);
                out.push_str(&line[at..end]);
            }
        }
        out
    }
}

/// `text`, a tool's name, a description or a command an ask holds, as
/// the question numbers it: [`approval_preview`], in rows after a
/// [`Gutter`], at most `rows` of them on a screen `cols` wide. A longer
/// one keeps what fits of its start in the larger half of the rows its
/// count leaves, and of its end in the rest, each row numbered as it is
/// in the whole text, and says between them what it leaves out
/// ([`count`]), after the indent and with no gutter, where no text an ask
/// holds can stand. In fewer rows than its count takes, it is its count
/// alone.
pub(super) fn numbered(text: &str, rows: usize, cols: usize, above: Above) -> Part {
    let text = approval_preview(text);
    let lines = text.matches('\n').count() + 1;
    let gutter = Gutter::of(&text, cols);
    let taken = gutter.rows(&text);
    let whole = |text: &str| Part {
        text: gutter.drawn(text, 1),
        left: None,
        rows: taken,
        lines,
        numbered: true,
    };
    if taken <= rows {
        return whole(&text);
    }
    let counted = |left: Left| row_starts(&count(left, above), cols, INDENT).len();
    let longest = Left::longest(&text).into_iter().map(counted).max();
    let room = rows.saturating_sub(longest.unwrap_or(1));
    let tail = room / 2;
    let start = head_end(&text, room - tail, gutter.wide, 0, 0);
    let end = tail_start(&text, tail, gutter.wide, 0).max(start);
    let hidden = &text[start..end];
    if hidden.is_empty() || hidden == "\n" {
        return whole(&text);
    }
    let left = Left::of(hidden);
    let said = count(left, above);
    let after = 1 + text[..end].matches('\n').count();
    let (head, tail) = (&text[..start], &text[end..]);
    let mut drawn = Vec::new();
    let mut rows = counted(left);
    if !head.is_empty() {
        drawn.push(gutter.drawn(head, 1));
        rows += gutter.rows(head);
    }
    drawn.push(format!("{}{said}", " ".repeat(INDENT)));
    if !tail.is_empty() {
        drawn.push(gutter.drawn(tail, after));
        rows += gutter.rows(tail);
    }
    Part {
        text: drawn.join("\n"),
        left: Some(left),
        rows,
        lines,
        numbered: true,
    }
}
