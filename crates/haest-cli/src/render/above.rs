//! The open prompt: while the human may be typing, every line goes above
//! the prompt, never onto the line being typed. `haest attach` keeps the
//! prompt open while turns run, so the answer goes there too.

use std::{io::Write, sync::mpsc::Sender};

use super::{Renderer, Tone, blocks::Gap};

impl<O: Write, E: Write> Renderer<O, E> {
    /// The line prompt opens on the next row, and lines go to `above` (its
    /// printer; None where the terminal has none) until it closes. An
    /// answer's line open on the screen ends first (the rest of the answer
    /// goes above the prompt); a start the last prompt closed on, not on
    /// the screen yet, goes on above this one, whole. A block just before
    /// the prompt gets its blank row, as anything after a block does. One
    /// call: no frame is drawn between that row and the switch. The spinner
    /// leaves its row: the prompt's line is rustyline's.
    pub(crate) fn prompt_opens(&mut self, above: Option<Sender<String>>) {
        // `answer` empties `answer_line` whenever it writes to stdout: only
        // one of the two is ever open.
        if self.answer_line.is_empty() {
            self.end_line();
        }
        self.under_the_prompt();
        self.unspin();
        self.above = above;
    }

    /// The line prompt closed, on the `line` the human gave (None when it
    /// gave none: interrupted, or the input ended): lines go to stderr
    /// again, and the rows the prompt took for `line` are drawn again as
    /// the human's turn ([`Self::echo_over_the_prompt`]).
    pub(crate) fn prompt_closes(&mut self, line: Option<&str>) {
        self.unspin();
        self.above = None;
        if let Some(line) = line {
            self.echo_over_the_prompt(line);
        }
    }

    /// The line prompt is, or is about to be, the row after the screen's
    /// last: a block there gets its blank row before it. `haest attach`
    /// keeps the prompt open while turns run, and the REPL's has background
    /// frames drawn above it: what a frame draws above the open prompt is
    /// set off from it the same way ([`Self::frame`]).
    pub(super) fn under_the_prompt(&mut self) {
        if self.gap == Gap::Block {
            // Never held for a question's answer: the question and the
            // prompt both read the terminal (`TermUi::stdin`), one at a
            // time. A held row would come once the question is answered,
            // under whatever it held.
            debug_assert!(
                self.held.is_none(),
                "a question's held output under the open prompt"
            );
            self.put_line(Tone::Plain, String::new());
        }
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
