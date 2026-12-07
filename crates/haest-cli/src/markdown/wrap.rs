//! Text in rows no wider than a width, measured a row at a time as the
//! terminal measures it (a variation selector widens the character before
//! it: `⚠️` takes two columns). Inline text is folded ([`wrap`]); text
//! kept as it is (code, tool output, what was typed) is cut
//! ([`keep`](fn@keep)). One tab rule for both ([`tabs`]).
//!
//! One fold for every caller: prose breaks at its spaces ([`WORDS`]), the
//! banner's rows between their parts, then at spaces, then after a path's
//! `/`. Each unit goes on the row being filled if it fits there, else on
//! a row of its own if it fits a row, else is folded at the next break of
//! the list, then between its characters. A separator a row breaks at goes
//! ([`Break::Between`]); one a row breaks after stays ([`Break::After`]).

mod keep;
#[cfg(test)]
mod tests;

use std::ops::Range;

pub(crate) use keep::{keep, kept_rows};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::line::{self, BREAK, Line, Span};

/// A tab reaches the next multiple of this many columns.
const TAB_STOP: usize = 4;

/// Where a row may break.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Break {
    /// At this separator, which goes: no row starts or ends with it.
    Between(&'static str),
    /// After this one, which stays at the end of the row before.
    After(&'static str),
}

/// Prose: rows break at spaces.
pub(crate) const WORDS: &[Break] = &[Break::Between(" ")];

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

/// `spans` in rows of at most `width` columns, broken where `breaks` say,
/// the first the widest unit; a [`BREAK`] span ends a row. Only a
/// character wider than `width` on its own makes a wider row.
pub(crate) fn wrap(spans: &[Span], width: usize, breaks: &[Break]) -> Vec<Line> {
    let mut rows = Vec::new();
    let mut parts = spans.split(|span| span.text == BREAK).peekable();
    while let Some(part) = parts.next() {
        let folded = fold(&Line::from(part.to_vec()), width, breaks);
        // A break ends its row, an empty one too; the text's end does not.
        if folded.is_empty() && parts.peek().is_some() {
            rows.push(Line::default());
        }
        rows.extend(folded);
    }
    rows
}

/// `line`, which holds no [`BREAK`], folded as [`wrap`] says.
fn fold(line: &Line, width: usize, breaks: &[Break]) -> Vec<Line> {
    let text = line.text();
    let mut rows = Rows {
        text: &text,
        width,
        breaks,
        done: Vec::new(),
        row: None,
    };
    rows.unit(0..text.len(), 0);
    rows.end_row();
    rows.done.into_iter().map(|row| piece(line, row)).collect()
}

struct Rows<'a> {
    text: &'a str,
    width: usize,
    breaks: &'a [Break],
    /// The rows filled, as bytes of the text.
    done: Vec<Range<usize>>,
    /// The row being filled.
    row: Option<Range<usize>>,
}

impl Rows<'_> {
    /// The unit at `range`, `depth` breaks into the list: past its end, a
    /// character.
    fn unit(&mut self, range: Range<usize>, depth: usize) {
        let range = self.trimmed(range);
        if range.is_empty() {
            return;
        }
        let (text, width) = (self.text, self.width);
        let fits = |from: usize| text[from..range.end].width() <= width;
        if let Some(row) = self.row.as_mut().filter(|row| fits(row.start)) {
            row.end = range.end;
            return;
        }
        self.end_row();
        // A character wider than a row goes on one of its own.
        if fits(range.start) || depth > self.breaks.len() {
            self.row = Some(range);
            return;
        }
        let at = range.start;
        for unit in units(&text[range], self.breaks.get(depth)) {
            self.unit(at + unit.start..at + unit.end, depth + 1);
        }
    }

    fn end_row(&mut self) {
        self.done.extend(self.row.take());
    }

    /// `range` without the [`Break::Between`] separators at its ends: a
    /// row starts and ends with text, and only a run inside it is kept.
    fn trimmed(&self, mut range: Range<usize>) -> Range<usize> {
        let between = self.breaks.iter().filter_map(|at| match at {
            Break::Between(sep) if !sep.is_empty() => Some(*sep),
            _ => None,
        });
        loop {
            let s = &self.text[range.clone()];
            if let Some(sep) = between.clone().find(|&sep| s.starts_with(sep)) {
                range.start += sep.len();
            } else if let Some(sep) = between.clone().find(|&sep| s.ends_with(sep)) {
                range.end -= sep.len();
            } else {
                return range;
            }
        }
    }
}

/// The units `s` is made of, split at `at` (none: its characters).
fn units(s: &str, at: Option<&Break>) -> Vec<Range<usize>> {
    let (sep, stays) = match at {
        Some(Break::Between(sep)) => (*sep, false),
        Some(Break::After(sep)) => (*sep, true),
        None => {
            let chars = s.char_indices().map(|(i, c)| i..i + c.len_utf8());
            return chars.collect();
        }
    };
    let mut from = 0;
    let mut out = Vec::new();
    for (i, _) in s.match_indices(sep) {
        let after = i + sep.len();
        out.push(from..if stays { after } else { i });
        from = after;
    }
    out.push(from..s.len());
    out
}

/// The part of `line` at the bytes `range` of its text, in its styles,
/// neighbours that look and link the same in one span.
fn piece(line: &Line, range: Range<usize>) -> Line {
    let mut at = 0;
    let mut spans = Vec::new();
    for span in &line.spans {
        let start = at;
        at += span.text.len();
        let (from, to) = (range.start.max(start), range.end.min(at));
        if from < to {
            let text = span.text[from - start..to - start].to_owned();
            line::push(
                &mut spans,
                Span {
                    text,
                    ..span.clone()
                },
            );
        }
    }
    Line::from(spans)
}
