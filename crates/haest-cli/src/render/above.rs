//! The open prompt: while the human may be typing, every line goes above
//! the prompt, never onto the line being typed. `haest attach` keeps the
//! prompt open while turns run, so the answer goes there too.

use std::{io::Write, sync::mpsc::Sender};

use super::{Renderer, Tone};

impl<O: Write, E: Write> Renderer<O, E> {
    /// Lines go to the open prompt's printer (Some), or to stderr again
    /// once it closed (None); the line prompt opens with
    /// [`Self::prompt_opens`]. The spinner leaves its row first: the
    /// prompt's line is rustyline's.
    pub(crate) fn set_above(&mut self, above: Option<Sender<String>>) {
        self.unspin();
        self.above = above;
    }

    /// The REPL prompt is open (at the line prompt, or the pane's): the
    /// human is (or may be) typing.
    pub(crate) fn prompting(&self) -> bool {
        self.above.is_some() || self.reading
    }

    /// Answer text while the prompt is open: each whole line above it, the
    /// rest kept until its line ends ([`Self::end_line`] says the rest).
    /// Its end sets it off as a block, as an answer on stdout.
    pub(super) fn answer_above(&mut self, text: &str) {
        self.answered |= !text.is_empty();
        self.answer_line.push_str(text);
        while let Some(end) = self.answer_line.find('\n') {
            let line: String = self.answer_line.drain(..=end).collect();
            self.put_line(Tone::Plain, line.trim_end_matches('\n').to_string());
        }
        self.open_line = !self.answer_line.is_empty();
    }
}
