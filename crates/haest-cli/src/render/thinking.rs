//! The model's thinking, as it streams: a block of its own on stderr
//! (stdout stays the answer only), set off by a blank row on either side.
//! A `∴ Thinking` header, then the text under it in the transcript's
//! margin, dim and italic, folded at the width a whole row at a time: a row
//! goes out once the next word starts the row after it, the last one when
//! its line ends or the thought does. The spinner stays below it meanwhile.

use std::io::Write;

use super::{Renderer, Tone, blocks::Gap, inert, lead::Lead};
use crate::markdown::{Span, WORDS, wrap};

/// The thought's header.
const HEADER: &str = "∴ Thinking";

/// What sets each of its rows in: the answer's margin.
const MARGIN: &str = "  ";

/// The thinking block on the screen, if any.
#[derive(Debug, Default)]
pub(super) struct Thought {
    /// Its header is out, and the block has not ended.
    open: bool,
    /// Its text since the last row that went out, up to the end of its
    /// line: what the next rows are folded from.
    line: String,
    /// A row of it is out: a blank line in its text is a blank row.
    shown: bool,
    /// A blank row is due before its next row (a run of blank lines is
    /// one; none at its end).
    blank: bool,
}

impl<O: Write, E: Write> Renderer<O, E> {
    /// A piece of the model's thinking.
    pub(super) fn think(&mut self, text: &str) {
        // A provider that hides the thinking text (Anthropic's `display:
        // "omitted"`) still sends its block, empty.
        if text.is_empty() {
            return;
        }
        if !self.thought.open {
            // The text block before it is whole: what the drawing holds of
            // it is drawn above the thought.
            self.end_answer();
            self.open_block();
            self.put_line(Tone::Dim, HEADER.into());
            self.thought.open = true;
        }
        for (i, piece) in inert(text).replace('\t', " ").split('\n').enumerate() {
            if i > 0 {
                // Its line ended: blank when nothing of it is left to go
                // out (the fold always keeps a row back until the end).
                let blank = self.thought.line.trim().is_empty();
                self.thought_rows(true);
                self.thought.line.clear();
                self.thought.blank |= blank && self.thought.shown;
            }
            self.thought.line.push_str(piece);
            self.thought_rows(false);
        }
    }

    /// The rows of the thought's line that are whole: all but the last,
    /// which more text may still join, or all of them (`all`) when its
    /// line has ended.
    fn thought_rows(&mut self, all: bool) {
        let room = Lead::room((self.columns)());
        let rows = wrap(&[Span::plain(self.thought.line.as_str())], room, WORDS);
        let out = if all {
            rows.len()
        } else {
            rows.len().saturating_sub(1)
        };
        if out == 0 {
            return;
        }
        let rest = match rows.get(out) {
            // The words the last row holds, and the space after them that
            // the fold dropped: the next piece's word starts after it.
            Some(last) if self.thought.line.ends_with(' ') => last.text() + " ",
            Some(last) => last.text(),
            None => String::new(),
        };
        for row in &rows[..out] {
            if std::mem::take(&mut self.thought.blank) {
                self.put_line(Tone::Plain, String::new());
            }
            self.put_line(Tone::Thought, format!("{MARGIN}{}", row.text()));
            self.thought.shown = true;
        }
        self.thought.line = rest;
    }

    /// The thought, if one is on the screen, is over: its last row goes
    /// out, and what follows it starts after a blank row.
    pub(super) fn end_thinking(&mut self) {
        if !self.thought.open {
            return;
        }
        self.thought_rows(true);
        self.thought = Thought::default();
        self.gap = Gap::Block;
    }
}

#[cfg(test)]
mod tests;
