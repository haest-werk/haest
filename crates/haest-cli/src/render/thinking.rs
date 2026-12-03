//! The model's thinking, as it streams: dimmed on stderr (stdout stays the
//! answer only) under a `thinking` line, and ended by a blank line before
//! whatever the turn does next. While the prompt is open or a question
//! waits, it goes a whole line at a time, as every other line does.

use std::{
    io::Write,
    time::{Duration, Instant},
};

use super::{DIM, Renderer, inert};

/// A thought that sends nothing for this long has paused: the spinner
/// comes back below it.
const THOUGHT_PAUSE: Duration = Duration::from_secs(1);

/// The thinking block on the screen, if any.
#[derive(Debug, Default)]
pub(super) struct Thought {
    /// Its `thinking` line is written, and the block has not ended.
    open: bool,
    /// Its text since its last whole line, while lines go whole.
    line: String,
    /// How many line ends its text on the screen ends with, in a row: 0
    /// while stderr is in the middle of its line, 2 after a blank line.
    ends: usize,
    /// When its last piece came.
    last: Option<Instant>,
}

impl<O: Write, E: Write> Renderer<O, E> {
    /// A piece of the model's thinking, come at `now`.
    pub(super) fn think(&mut self, text: &str, now: Instant) {
        // A provider that hides the thinking text (Anthropic's `display:
        // "omitted"`) still sends its block, empty.
        if text.is_empty() {
            return;
        }
        self.thought.last = Some(now);
        if !self.thought.open {
            // The text block before it is whole: what the drawing holds of
            // it is drawn above the thought.
            self.end_answer();
            let header = self.paint(DIM, "thinking");
            self.put_line(header);
            self.thought.open = true;
            self.thought.ends = 1;
        }
        self.thought.line.push_str(&inert(text));
        if self.prompting() || self.held.is_some() {
            while let Some(end) = self.thought.line.find('\n') {
                let line: String = self.thought.line.drain(..=end).collect();
                self.thought_line(line.trim_end_matches('\n'));
            }
            return;
        }
        let text = std::mem::take(&mut self.thought.line);
        self.unspin();
        let piece = self.paint(DIM, &text);
        let _ = write!(self.err, "{piece}");
        let _ = self.err.flush();
        let ends = text.len() - text.trim_end_matches('\n').len();
        self.thought.ends = if ends == text.len() {
            self.thought.ends + ends
        } else {
            ends
        };
    }

    /// One whole line of the thought.
    fn thought_line(&mut self, line: &str) {
        let painted = self.paint(DIM, line);
        self.put_line(painted);
        self.thought.ends = if line.is_empty() {
            self.thought.ends + 1
        } else {
            1
        };
    }

    /// The thought, if one is on the screen, is over: its last line ends,
    /// and a blank line follows it.
    pub(super) fn end_thinking(&mut self) {
        if !self.thought.open {
            return;
        }
        let rest = std::mem::take(&mut self.thought.line);
        if !rest.is_empty() {
            self.thought_line(&rest);
        }
        self.end_err_line();
        if self.thought.ends < 2 {
            self.put_line(String::new());
        }
        self.thought = Thought::default();
    }

    /// A thought is streaming: its last piece came less than
    /// [`THOUGHT_PAUSE`] before `now`. Its text takes the spinner's place.
    pub(super) fn thinking_shows(&self, now: Instant) -> bool {
        self.thought.open
            && (self.thought.last).is_some_and(|t| now.saturating_duration_since(t) < THOUGHT_PAUSE)
    }

    /// stderr is in the middle of a thought's line: it ends there, so
    /// what comes next starts a line of its own.
    pub(super) fn end_err_line(&mut self) {
        if self.thought.open && self.thought.ends == 0 {
            let _ = writeln!(self.err);
            self.thought.ends = 1;
        }
    }
}

#[cfg(test)]
mod tests;
