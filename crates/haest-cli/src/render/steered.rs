//! Lines the human typed in the TUI's pane while a turn ran, sent to join
//! it (`queued_input`, T68): each is drawn as the human's turn when it
//! enters the conversation, not as it was typed, so the transcript shows
//! it where the model read it. The stream does not say whose input a
//! `user` frame carries; a line this terminal sent is in it as typed,
//! unless a mod's `prompt.submit` rewrote it, and lines that landed at one
//! step are one message (joined by blank lines). A line no input showed
//! is drawn once the turn that read it ended.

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
    /// that it holds is drawn as the human's turn, oldest first.
    pub(super) fn entered(&mut self, input: &str) {
        let (inside, rest) = std::mem::take(&mut self.steered)
            .into_iter()
            .partition::<Vec<_>, _>(|line| holds(input, line));
        self.steered = rest.into();
        for line in inside {
            self.echo(&line);
        }
    }
}

/// Whether `input` is `line`, or holds it as one of the inputs joined into
/// it (by a blank line, as the conversation joins steering).
fn holds(input: &str, line: &str) -> bool {
    const BETWEEN: &str = "\n\n";
    input == line
        || input
            .strip_prefix(line)
            .is_some_and(|r| r.starts_with(BETWEEN))
        || input
            .strip_suffix(line)
            .is_some_and(|r| r.ends_with(BETWEEN))
        || input.contains(&format!("{BETWEEN}{line}{BETWEEN}"))
}

#[cfg(test)]
mod tests {
    use super::holds;

    /// A line is found as a whole input among those joined, never as a
    /// piece of another's words.
    #[test]
    fn a_line_is_held_as_a_whole_input_only() {
        assert!(holds("also this", "also this"));
        assert!(holds("first\n\nalso this", "also this"));
        assert!(holds("also this\n\na job ended", "also this"));
        assert!(holds("a\n\nalso this\n\nb", "also this"));
        assert!(!holds("say also this twice", "also this"));
        assert!(!holds("also this, and more", "also this"));
    }
}
