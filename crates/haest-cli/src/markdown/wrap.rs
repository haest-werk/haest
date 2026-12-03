//! Text in rows no wider than a width, measured a row at a time as the
//! terminal measures it (a variation selector widens the character before
//! it: `⚠️` takes two columns). Inline text is folded ([`wrap`]); text
//! kept as it is (code, tool output, what was typed) is cut ([`keep`]).
//! One tab rule for both ([`tabs`]).

use std::mem::{replace, take};

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::line::{self, BREAK, Line, Span};

/// A tab reaches the next multiple of this many columns.
const TAB_STOP: usize = 4;

/// `text` with each tab as the spaces to its stop ([`TAB_STOP`]), from
/// column `column`: a tab in a cell would move the terminal's cursor.
pub(super) fn tabs(text: &str, mut column: usize) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' => {
                let n = TAB_STOP - column % TAB_STOP;
                out.extend(std::iter::repeat_n(' ', n));
                column += n;
            }
            '\n' => {
                out.push(c);
                column = 0;
            }
            c => {
                out.push(c);
                column += c.width().unwrap_or(0);
            }
        }
    }
    out
}

/// `spans` in rows of at most `width` columns, every character kept (a run
/// of spaces too): a row breaks after the last space that fits, or inside
/// a word wider than a row, and a row it breaks into starts at its first
/// word. A line break in the text ends a row; an empty text is one empty
/// row. Only a character wider than `width` on its own makes a wider row.
pub(crate) fn keep(spans: &[Span], width: usize) -> Vec<Line> {
    let width = width.max(1);
    let mut rows: Vec<Vec<(char, usize)>> = Vec::new();
    let mut row: Vec<(char, usize)> = Vec::new();
    // Where the row may be cut: right after its last space.
    let mut cut: Option<usize> = None;
    // The row goes on a line a break cut (not one a line break started).
    let mut goes_on = false;
    for (c, at) in cells(spans) {
        if c == '\n' {
            rows.push(take(&mut row));
            (cut, goes_on) = (None, false);
            continue;
        }
        if c == ' ' && row.is_empty() && goes_on {
            continue;
        }
        row.push((c, at));
        if row.len() > 1 && columns(&row) > width {
            // What goes on: this character, with the one it widens.
            let mut moved = row.split_off(row.len() - 1);
            if c.width() == Some(0) && row.len() > 1 {
                moved.splice(0..0, row.pop());
            }
            let rest = match cut {
                Some(at) if at < row.len() => row.split_off(at),
                _ => Vec::new(),
            };
            while row.last().is_some_and(|(c, _)| *c == ' ') {
                row.pop();
            }
            rows.push(replace(&mut row, rest));
            (cut, goes_on) = (None, true);
            // A space that would start the row goes with the break.
            if !(c == ' ' && row.is_empty()) {
                row.extend(moved);
            }
        }
        if c == ' ' {
            cut = Some(row.len());
        }
    }
    rows.push(row);
    rows.into_iter()
        .map(|row| {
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
        })
        .collect()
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

/// The columns `row` takes on a terminal, measured whole.
fn columns(row: &[(char, usize)]) -> usize {
    row.iter().map(|(c, _)| *c).collect::<String>().width()
}

/// `spans` in rows of at most `width` columns. Only a character wider than
/// `width` on its own (a wide one in a 1-column room) makes a wider row.
pub(crate) fn wrap(spans: &[Span], width: usize) -> Vec<Line> {
    let mut rows = Rows {
        width,
        ..Rows::default()
    };
    // The word being read, and the space before it.
    let mut word: Vec<Span> = Vec::new();
    let mut before: Option<Span> = None;
    // The first space after the last word: the next word's `before`.
    let mut gap: Option<Span> = None;
    for span in spans {
        if span.text == BREAK {
            rows.word(take(&mut word), before.take());
            gap = None;
            rows.end_row();
            continue;
        }
        let piece = |text: &str| Span {
            text: text.into(),
            style: span.style,
            link: span.link.clone(),
        };
        for (i, text) in span.text.split(' ').enumerate() {
            if i > 0 {
                rows.word(take(&mut word), before.take());
                gap.get_or_insert_with(|| piece(" "));
            }
            if !text.is_empty() {
                if word.is_empty() {
                    before = gap.take();
                }
                line::push(&mut word, piece(text));
            }
        }
    }
    rows.word(word, before);
    if !rows.row.is_empty() {
        rows.end_row();
    }
    rows.rows
}

#[derive(Default)]
struct Rows {
    width: usize,
    rows: Vec<Line>,
    /// The row being filled, and the columns it takes.
    row: Vec<Span>,
    used: usize,
}

impl Rows {
    /// `word` after the row, `before` between them, on the next row when it
    /// does not fit; cut when no row holds it.
    fn word(&mut self, word: Vec<Span>, before: Option<Span>) {
        if word.is_empty() {
            return;
        }
        let wide = line::width(&word);
        if self.used > 0 {
            let gap = before.as_ref().map_or(0, Span::width);
            if self.used + gap + wide <= self.width {
                self.row.extend(before);
                self.used += gap + wide;
                return word.into_iter().for_each(|s| line::push(&mut self.row, s));
            }
            self.end_row();
        }
        if wide <= self.width {
            self.used = wide;
            return word.into_iter().for_each(|s| line::push(&mut self.row, s));
        }
        for span in word {
            for c in span.text.chars() {
                self.put(Span {
                    text: c.into(),
                    style: span.style,
                    link: span.link.clone(),
                });
            }
        }
    }

    /// One character at the end of the row, or on the next one when the
    /// row would be too wide with it (measured with it: a variation
    /// selector can widen the character before it).
    fn put(&mut self, c: Span) {
        line::push(&mut self.row, c.clone());
        let used = line::width(&self.row);
        if used <= self.width || self.used == 0 {
            self.used = used;
            return;
        }
        if let Some(last) = self.row.last_mut() {
            last.text.pop();
            if last.text.is_empty() {
                self.row.pop();
            }
        }
        self.end_row();
        self.used = c.width();
        self.row.push(c);
    }

    fn end_row(&mut self) {
        self.rows.push(Line::from(take(&mut self.row)));
        self.used = 0;
    }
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
