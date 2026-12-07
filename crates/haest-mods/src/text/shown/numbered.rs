//! A part of an ask in rows haest wraps itself: after a gutter that holds
//! the number of the line the row is on ([`numbered`]), or after the
//! indent alone ([`block`]), so no text an ask holds starts a row. Only
//! haest's own words (a heading, `Allow`, a count) do.

use std::fmt::Write as _;

use super::{
    Part,
    count::{Above, Left, count},
    rows::{INDENT, cells, drawn_rows, head_end, row_starts, tail_start},
};
use crate::text::approval_preview;

/// What ends a numbered row's gutter, between its line's number and its
/// text: `  12 │ rm -rf ./build`.
pub const BAR: &str = " │ ";

/// The gutter before each row haest wraps: the indent, then, for a
/// numbered text, a line's number right-aligned (blank on a row that goes
/// on a line) and [`BAR`]. And the columns that leave for the text.
struct Gutter {
    /// The digits of the last line's number; none for the indent alone.
    digits: Option<usize>,
    wide: usize,
}

impl Gutter {
    /// The gutter of `text`'s numbered rows on a screen `cols` wide, as
    /// wide as its last line's number.
    fn numbered(text: &str, cols: usize) -> Self {
        let digits = (text.matches('\n').count() + 1).to_string().len();
        let gutter = INDENT + digits + BAR.chars().map(cells).sum::<usize>();
        Self::of(Some(digits), gutter, cols)
    }

    /// The indent alone, on a screen `cols` wide.
    fn indent(cols: usize) -> Self {
        Self::of(None, INDENT, cols)
    }

    /// A gutter `gutter` columns wide on a screen `cols` wide. A screen too
    /// narrow for it and 2 columns of text gets 2 columns anyway, and
    /// wraps them.
    fn of(digits: Option<usize>, gutter: usize, cols: usize) -> Self {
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
    /// numbered (for a numbered gutter), counting from `first`.
    fn drawn(&self, text: &str, first: usize) -> String {
        let mut out = String::new();
        for (n, line) in text.split('\n').enumerate() {
            let starts = row_starts(line, self.wide, 0);
            for (r, &at) in starts.iter().enumerate() {
                let end = starts.get(r + 1).copied().unwrap_or(line.len());
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&" ".repeat(INDENT));
                if let Some(digits) = self.digits {
                    let number = if r == 0 {
                        (first + n).to_string()
                    } else {
                        String::new()
                    };
                    let _ = write!(out, "{number:>digits$}{BAR}");
                }
                out.push_str(&line[at..end]);
            }
        }
        out
    }
}

/// `text`, a tool's name, a description or a command an ask holds, as
/// the question numbers it: [`approval_preview`], in rows after a gutter
/// (the indent, the line's number on its first row, then [`BAR`]), at
/// most `rows` of them on a screen `cols` wide. A longer one keeps what
/// fits of its start in the larger half of the rows its count leaves, and
/// of its end in the rest, each row numbered as it is in the whole text,
/// and says between them what it leaves out (`⟨412 more lines, 9120
/// characters⟩`), `above` saying where else that is drawn ([`Above`]),
/// after the indent and with no gutter, where no text an ask holds can
/// stand. In fewer rows than its count takes, it is its count alone.
#[must_use]
pub fn numbered(text: &str, rows: usize, cols: usize, above: Above) -> Part {
    let text = approval_preview(text);
    let lines = text.matches('\n').count() + 1;
    let gutter = Gutter::numbered(&text, cols);
    let taken = gutter.rows(&text);
    let whole = |text: &str| Part {
        text: gutter.drawn(text, 1),
        left: None,
        rows: taken,
        lines,
        own_rows: true,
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
        own_rows: true,
    }
}

/// `text`, a description an ask holds, on lines of its own as written:
/// [`approval_preview`], in rows haest wraps itself after the indent, at
/// most `rows` of them on a screen `cols` wide, so a terminal wraps none
/// of it to start a row. One longer than that is [`numbered`] and cut,
/// `above` saying where else what it leaves out is drawn, as any part cut
/// on lines of its own is.
#[must_use]
pub fn block(text: &str, rows: usize, cols: usize, above: Above) -> Part {
    let shown = approval_preview(text);
    let gutter = Gutter::indent(cols);
    let taken = gutter.rows(&shown);
    if taken > rows {
        return numbered(text, rows, cols, above);
    }
    Part {
        text: gutter.drawn(&shown, 1),
        left: None,
        rows: taken,
        lines: shown.matches('\n').count() + 1,
        own_rows: true,
    }
}
