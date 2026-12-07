//! Text kept as it is (code, tool output, what was typed) cut into rows
//! ([`keep`]), every character kept, each row measured as the terminal
//! measures it.

use std::mem::take;

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::tabs;
use crate::markdown::line::{self, Line, Span};

/// `spans` in rows of at most `width` columns, every character kept (a run
/// of spaces too): a row breaks after the last space that fits, or inside
/// a word wider than a row, and a row it breaks into starts at its first
/// word. A line break in the text ends a row; an empty text is one empty
/// row. Only a character wider than `width` on its own makes a wider row.
pub(crate) fn keep(spans: &[Span], width: usize) -> Vec<Line> {
    let mut kept = Kept {
        width: width.max(1),
        ..Kept::default()
    };
    for (c, at) in cells(spans) {
        kept.push(c, at);
    }
    kept.rows.push(kept.row.cells);
    let line = |row: Vec<(char, usize)>| {
        let mut out = Vec::new();
        for (c, at) in row {
            let from = &spans[at];
            let span = Span {
                text: c.into(),
                style: from.style,
                link: from.link.clone(),
            };
            line::push(&mut out, span);
        }
        Line::from(out)
    };
    kept.rows.into_iter().map(line).collect()
}

/// `text`, plain, in the rows [`keep`] cuts it into at `width` columns, a
/// string each: the rows the TUI's pane draws a line of the renderer's in.
pub(crate) fn kept_rows(text: &str, width: usize) -> Vec<String> {
    keep(&[Span::plain(text)], width)
        .iter()
        .map(Line::text)
        .collect()
}

/// The rows [`keep`] cuts, each character with the span it is in.
#[derive(Default)]
struct Kept {
    width: usize,
    rows: Vec<Vec<(char, usize)>>,
    row: KeptRow,
    /// Where the row may be cut: right after its last space.
    cut: Option<usize>,
    /// The row goes on a line a break cut (not one a line break started).
    goes_on: bool,
}

impl Kept {
    /// `c`, from span `at`, after the row; the row cut when it gets too
    /// wide with it.
    fn push(&mut self, c: char, at: usize) {
        if c == '\n' {
            self.rows.push(take(&mut self.row).cells);
            (self.cut, self.goes_on) = (None, false);
            return;
        }
        if c == ' ' && self.row.cells.is_empty() && self.goes_on {
            return;
        }
        self.row.push(c, at);
        if self.row.cells.len() > 1 && self.row.used > self.width {
            self.break_before(c);
        }
        // A space the break let go of is no place to cut the next row.
        if c == ' ' && !self.row.cells.is_empty() {
            self.cut = Some(self.row.cells.len());
        }
    }

    /// The row is too wide with `c`, its last character: it ends after its
    /// last space, or before `c` (and the character `c` widens); what is
    /// cut off starts the next row.
    fn break_before(&mut self, c: char) {
        let mut row = take(&mut self.row).cells;
        let mut moved = row.split_off(row.len() - 1);
        if c.width() == Some(0) && row.len() > 1 {
            moved.splice(0..0, row.pop());
        }
        let mut rest = match self.cut {
            Some(at) if at < row.len() => row.split_off(at),
            _ => Vec::new(),
        };
        while row.last().is_some_and(|(c, _)| *c == ' ') {
            row.pop();
        }
        self.rows.push(row);
        (self.cut, self.goes_on) = (None, true);
        // A space that would start the row goes with the break.
        if !(c == ' ' && rest.is_empty()) {
            rest.extend(moved);
        }
        self.row = KeptRow::from(rest);
    }
}

/// A row [`keep`] fills, and the columns it takes, carried as it grows
/// rather than measured whole for every character.
#[derive(Default)]
struct KeptRow {
    cells: Vec<(char, usize)>,
    /// The columns `cells` take, as the terminal measures them whole (a
    /// variation selector widens the character before it).
    used: usize,
    /// The last plain character's place, and the columns before it. What
    /// comes after a plain one never changes the columns before it, so
    /// only the rest is measured again.
    plain: (usize, usize),
}

impl KeptRow {
    fn from(cells: Vec<(char, usize)>) -> Self {
        let mut row = Self::default();
        for (c, at) in cells {
            row.push(c, at);
        }
        row
    }

    fn push(&mut self, c: char, at: usize) {
        if plain(c) {
            self.plain = (self.cells.len(), self.used);
            self.cells.push((c, at));
            self.used += 1;
            return;
        }
        self.cells.push((c, at));
        let (from, before) = self.plain;
        let rest: String = self.cells[from..].iter().map(|(c, _)| *c).collect();
        self.used = before + rest.width();
    }
}

/// An ASCII character no selector after it can widen (a digit, `#` or `*`
/// and U+FE0F are an emoji): one column, whatever follows, and it leaves
/// the columns before it as they are.
fn plain(c: char) -> bool {
    c.is_ascii() && !c.is_ascii_digit() && !matches!(c, '#' | '*' | '\n')
}

/// Each character of `spans` with the span it is in, a tab as the spaces
/// to its stop.
fn cells(spans: &[Span]) -> Vec<(char, usize)> {
    let mut out = Vec::new();
    let mut column = 0;
    for (at, span) in spans.iter().enumerate() {
        let text = tabs(&span.text, column);
        for c in text.chars() {
            out.push((c, at));
        }
        column = text.rsplit('\n').next().map_or(0, |last| {
            if text.contains('\n') {
                last.width()
            } else {
                column + last.width()
            }
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::line::Style;

    fn texts(rows: &[Line]) -> Vec<String> {
        rows.iter().map(Line::text).collect()
    }

    fn plain(text: &str) -> Vec<Span> {
        vec![Span::plain(text)]
    }

    /// A row breaks after the last space that fits, or inside a word longer
    /// than a row; no character is lost and no space is folded.
    #[test]
    fn kept_text_breaks_after_the_last_space_that_fits_and_keeps_every_character() {
        let rows = keep(&plain("the quick brown fox jumps"), 10);
        assert_eq!(texts(&rows), ["the quick", "brown fox", "jumps"]);
        let long = keep(&plain("abcdefghijklmnop qr"), 6);
        assert_eq!(texts(&long), ["abcdef", "ghijkl", "mnop", "qr"]);
        let code = keep(&plain("    let  x = 1;"), 40);
        assert_eq!(texts(&code), ["    let  x = 1;"]);
    }

    /// A space right after a word that fills a row goes with the break, and
    /// leaves no blank row behind the next word.
    #[test]
    fn a_space_after_a_full_row_leaves_no_blank_row() {
        let rows = keep(&plain("xxxx yyyy zzzz"), 4);
        assert_eq!(texts(&rows), ["xxxx", "yyyy", "zzzz"]);
    }

    /// Each span keeps its style across a break.
    #[test]
    fn kept_text_keeps_each_style_across_a_break() {
        let red = Style::fg(crate::markdown::Color::Red);
        let spans = vec![Span::plain("plain "), Span::styled("red words here", red)];
        let rows = keep(&spans, 10);
        let in_red: String = rows
            .iter()
            .flat_map(|r| &r.spans)
            .filter(|s| s.style == red)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(in_red.replace(' ', ""), "redwordshere");
    }

    /// A tab is the spaces to its 4-column stop (the one rule, code's too);
    /// an empty text is one empty row.
    #[test]
    fn a_tab_reaches_its_stop_and_an_empty_text_is_one_row() {
        assert_eq!(texts(&keep(&plain("a\tb"), 80)), ["a   b"]);
        assert_eq!(keep(&plain(""), 80).len(), 1);
    }

    /// The columns a row takes, carried as it grows, are the columns it
    /// takes measured whole, after every character: selectors, keycaps,
    /// joined emoji, flags, a ligature, combining marks and wide text.
    #[test]
    fn a_row_carries_the_columns_it_takes_measured_whole() {
        let texts = [
            "plain words, and 12 digits # * too",
            "\u{26a0}\u{fe0f} a\u{fe0f} 1\u{fe0f}\u{20e3} #\u{fe0f}\u{20e3} 11\u{fe0f}",
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} x\u{1f1fa}\u{1f1f8}\u{1f1e9}",
            "\u{644}\u{627} e\u{301} \u{65e5}\u{672c}\u{8a9e} \u{1f600}\u{fe0e}",
        ];
        for text in texts {
            let mut row = KeptRow::default();
            for (i, c) in text.chars().enumerate() {
                row.push(c, 0);
                let whole: String = text.chars().take(i + 1).collect();
                assert_eq!(row.used, whole.width(), "{whole:?}");
            }
        }
    }

    /// `⚠️` takes two columns, as the terminal draws it: the row breaks
    /// before the one that does not fit, never between it and its selector.
    #[test]
    fn a_wide_emoji_counts_as_the_terminal_counts_it() {
        let warning = "\u{26a0}\u{fe0f}";
        let rows = keep(&plain(&warning.repeat(5)), 6);
        assert_eq!(texts(&rows), [warning.repeat(3), warning.repeat(2)]);
        assert!(rows.iter().all(|r| r.width() <= 6));
    }
}
