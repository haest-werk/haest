//! Text in rows no wider than a width, measured a row at a time as the
//! terminal measures it (a variation selector widens the character before
//! it: `⚠️` takes two columns). Inline text is folded ([`wrap`]); text
//! kept as it is (code, tool output, what was typed) is cut ([`keep`]).
//! One tab rule for both ([`tabs`]).

mod keep;

use std::mem::take;

pub(crate) use keep::keep;
use unicode_width::UnicodeWidthChar;

use super::line::{self, BREAK, Line, Span};

/// A tab reaches the next multiple of this many columns.
const TAB_STOP: usize = 4;

/// `text` with each tab as the spaces to its stop ([`TAB_STOP`]), from
/// column `column`: a tab in a cell would move the terminal's cursor.
pub(crate) fn tabs(text: &str, mut column: usize) -> String {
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
