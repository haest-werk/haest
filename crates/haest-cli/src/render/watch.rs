//! A watcher's view (`haest ctl events`, `haest attach`): a conversation
//! someone else may drive, so each input that enters it is written, except
//! the lines this terminal typed itself.

use std::io::Write;

use super::Renderer;

impl<O: Write, E: Write> Renderer<O, E> {
    /// A watcher's view: `haest ctl events` watches a conversation someone
    /// else drives, so each input that enters it is written, and its
    /// questions are answered elsewhere.
    pub(crate) fn watching(mut self) -> Self {
        self.watching = true;
        self
    }

    /// A watcher typed `line` into the conversation it watches: the next
    /// input to enter it is that line, already on the screen at the prompt,
    /// and is not written again. A slash command's input (a skill's body)
    /// is not what was typed, so the next input after one counts as it.
    #[cfg(any(feature = "daemon", test))]
    pub(crate) fn sent(&mut self, line: &str) {
        self.own.push_back(line.to_string());
    }

    /// Whether `input`, entering the conversation, is this terminal's own
    /// line ([`Self::sent`]), which it then no longer waits for.
    pub(super) fn own_input(&mut self, input: &str) -> bool {
        let Some(line) = self.own.front() else {
            return false;
        };
        let own = line == input || line.trim_start().starts_with('/');
        if own {
            self.own.pop_front();
        }
        own
    }
}
