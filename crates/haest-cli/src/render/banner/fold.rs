//! A banner row folded into rows no wider than its column. A row is parts
//! (` · ` between them), a part words (a space between them), a word
//! pieces of a path (each up to and with its `/`), a piece characters.
//! Each goes on the row being filled if it fits there, else starts the next
//! row if it fits a row, else is folded at the next of those, from where
//! the row is. A ` · ` or a space a row breaks at goes; a `/` stays. So a
//! row breaks between parts, words and path pieces before it cuts a word,
//! and nothing is cut short: every other character is on a row, in order.

use std::ops::Range;

use unicode_width::UnicodeWidthStr;

use crate::markdown::{Line, Span};

/// `line` in rows of at most `room` columns, each keeping its styles. Only
/// a character wider than `room` on its own makes a wider row.
pub(super) fn fold(line: &Line, room: usize) -> Vec<Line> {
    let text = line.text();
    let mut rows = Rows {
        text: &text,
        room,
        done: Vec::new(),
        row: None,
    };
    rows.unit(0..text.len(), Level::Row);
    rows.end_row();
    rows.done.into_iter().map(|row| piece(line, row)).collect()
}

/// What a unit of a row is, from the whole row down to a character.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Row,
    Part,
    Word,
    Piece,
    Char,
}

impl Level {
    /// The units one of this level is made of, at the bytes of `s`: split
    /// at a separator that goes with a break, or after one that stays.
    fn units(self, s: &str) -> Vec<Range<usize>> {
        let split = |sep: &str, stays: bool| {
            let mut from = 0;
            let mut out = Vec::new();
            for (i, _) in s.match_indices(sep) {
                let after = i + sep.len();
                out.push(from..if stays { after } else { i });
                from = after;
            }
            out.push(from..s.len());
            out
        };
        match self {
            Self::Row => split(" · ", false),
            Self::Part => split(" ", false),
            Self::Word => split("/", true),
            Self::Piece | Self::Char => {
                s.char_indices().map(|(i, c)| i..i + c.len_utf8()).collect()
            }
        }
    }

    fn below(self) -> Self {
        match self {
            Self::Row => Self::Part,
            Self::Part => Self::Word,
            Self::Word => Self::Piece,
            Self::Piece | Self::Char => Self::Char,
        }
    }
}

struct Rows<'a> {
    text: &'a str,
    room: usize,
    /// The rows filled, as bytes of the text.
    done: Vec<Range<usize>>,
    /// The row being filled.
    row: Option<Range<usize>>,
}

impl Rows<'_> {
    /// The unit at `range`, of `level`, on the rows.
    fn unit(&mut self, range: Range<usize>, level: Level) {
        if range.is_empty() {
            return;
        }
        let (text, room) = (self.text, self.room);
        let fits = |from: usize| text[from..range.end].width() <= room;
        if let Some(row) = self.row.as_mut().filter(|row| fits(row.start)) {
            row.end = range.end;
            return;
        }
        // A character wider than a row goes on one of its own.
        if fits(range.start) || level == Level::Char {
            self.end_row();
            self.row = Some(range);
            return;
        }
        for unit in level.units(&text[range.clone()]) {
            self.unit(
                range.start + unit.start..range.start + unit.end,
                level.below(),
            );
        }
    }

    fn end_row(&mut self) {
        self.done.extend(self.row.take());
    }
}

/// The part of `line` at the bytes `range` of its text, in its styles.
fn piece(line: &Line, range: Range<usize>) -> Line {
    let mut at = 0;
    let mut spans = Vec::new();
    for span in &line.spans {
        let start = at;
        at += span.text.len();
        let (from, to) = (range.start.max(start), range.end.min(at));
        if from < to {
            spans.push(Span {
                text: span.text[from - start..to - start].to_owned(),
                ..span.clone()
            });
        }
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests;
