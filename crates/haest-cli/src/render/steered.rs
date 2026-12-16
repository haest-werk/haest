//! Lines the human typed in the TUI's pane while a turn ran, sent to join
//! it (`queued_input`, T68): each is drawn as the human's turn when it
//! enters the conversation, not as it was typed, so the transcript shows
//! it where the model read it. The stream does not say whose input a
//! `user` frame carries; a line this terminal sent is in it as typed,
//! unless a mod's `prompt.submit` rewrote it. Each line is a message of its
//! own, but lines no turn read run as the human's next message, joined by
//! blank lines. A line no input showed is drawn once the turn that read it
//! ended.

use std::io::Write;

use super::Renderer;

impl<O: Write, E: Write> Renderer<O, E> {
    /// This terminal sent `line` to join the running turn: it is drawn as
    /// the human's turn once it enters the conversation
    /// ([`Self::entered`]).
    pub(crate) fn steering(&mut self, line: String) {
        self.steered.push_back(line);
    }

    /// `line`, sent by [`Self::steering`], came back unread (the human
    /// stopped first): it never entered, and is not drawn.
    pub(crate) fn unsteered(&mut self, line: &str) {
        if let Some(at) = self.steered.iter().position(|l| l == line) {
            self.steered.remove(at);
        }
    }

    /// The turn that read `line` ended: drawn now if no input showed it
    /// entering (a mod rewrote it on its way in).
    pub(crate) fn steered_read(&mut self, line: &str) {
        if let Some(at) = self.steered.iter().position(|l| l == line) {
            self.steered.remove(at);
            self.echo(line);
        }
    }

    /// `input` entered the conversation: each line this terminal steered
    /// that it holds is drawn as the human's turn, oldest first, one
    /// drawing per time the input holds it: the same line steered twice
    /// and landing at two steps is drawn at each, not both at the first.
    pub(super) fn entered(&mut self, input: &str) {
        let mut segments: Vec<&str> = input.split("\n\n").collect();
        let mut inside = Vec::new();
        self.steered.retain(|line| match span(&segments, line) {
            Some(held) => {
                segments.drain(held);
                inside.push(line.clone());
                false
            }
            None => true,
        });
        for line in inside {
            self.echo(&line);
        }
    }
}

/// The `segments` of `input` (split by the blank line the human's unread
/// lines are joined with) whose join is `line`, if it holds it as whole
/// inputs: never as a piece of another's words.
fn span(segments: &[&str], line: &str) -> Option<std::ops::Range<usize>> {
    for start in 0..segments.len() {
        let mut joined = String::new();
        for (offset, segment) in segments[start..].iter().enumerate() {
            if offset > 0 {
                joined.push_str("\n\n");
            }
            joined.push_str(segment);
            if joined == line {
                return Some(start..start + offset + 1);
            }
            if joined.len() >= line.len() {
                break;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::{Renderer, span};

    /// A line is found as whole inputs among those joined, never as a
    /// piece of another's words.
    #[test]
    fn a_line_is_held_as_whole_inputs_only() {
        let held = |input: &str, line: &str| span(&input.split("\n\n").collect::<Vec<_>>(), line);
        assert!(held("also this", "also this").is_some());
        assert!(held("first\n\nalso this", "also this").is_some());
        assert!(held("also this\n\na job ended", "also this").is_some());
        assert!(held("a\n\nalso this\n\nb", "also this").is_some());
        assert!(held("x\n\na\n\nb", "a\n\nb").is_some());
        assert!(held("say also this twice", "also this").is_none());
        assert!(held("also this, and more", "also this").is_none());
    }

    /// The same line steered twice, landing at two steps, is drawn from
    /// the queue once per landing.
    #[test]
    fn a_duplicate_line_is_taken_once_per_landing() {
        let mut renderer = Renderer::new(io::sink(), io::sink(), false, false);
        renderer.steering("again".into());
        renderer.steering("again".into());
        renderer.entered("again");
        assert_eq!(renderer.steered.len(), 1);
        renderer.entered("again");
        assert!(renderer.steered.is_empty());
    }
}
