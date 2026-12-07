//! A watcher's view (`haest ctl events`, `haest attach`): a conversation
//! someone else may drive, so each input that enters it is written, except
//! the lines this terminal typed itself.
//!
//! The stream does not say whose input a `user` frame carries (`attach`
//! put nothing new on the wire), and the session may change a line on its
//! way in: what the `max_agent_turns` gate held rides in with it, a mod
//! rewrites it, a slash command expands, lines steered into a running turn
//! are joined. What the wire does say is when a line is done: a turn's
//! reply comes after the turn's last frame, so once its request is
//! answered the line has entered the conversation, or never will (a
//! command that ran no turn). Until then an input with the line's text is
//! that line, already at the prompt; an input that came back changed is
//! written, as it entered.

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

    /// The conversation's /compact is another terminal's to stop (`haest
    /// attach` to a session a terminal hosts, whose /compact only that
    /// terminal's Ctrl+C stops): the pane's activity row shows it with no
    /// stop key.
    #[cfg(feature = "daemon")]
    pub(crate) fn compaction_elsewhere(&mut self) {
        self.pane_rows.compaction_elsewhere();
    }

    /// This terminal sent `line` as a turn, by the request `request`: until
    /// that request is answered ([`Self::replied`]), an input that enters
    /// with the same text is that line, already on the screen at the
    /// prompt, and is not written again. A slash command's input (a skill's
    /// body) is not what was typed, so the next input no line claims counts
    /// as the oldest command's.
    #[cfg(any(feature = "daemon", test))]
    pub(crate) fn sent(&mut self, request: String, line: String) {
        self.own.push_back((request, line));
    }

    /// The request `request` was answered: the line it sent is no longer
    /// waited for, whatever it came back as.
    #[cfg(any(feature = "daemon", test))]
    pub(crate) fn replied(&mut self, request: &str) {
        self.own.retain(|(sent, _)| sent != request);
    }

    /// Whether `input`, entering the conversation, is a line this terminal
    /// sent ([`Self::sent`]), which it then no longer waits for.
    pub(super) fn own_input(&mut self, input: &str) -> bool {
        let at = (self.own.iter().position(|(_, line)| line == input))
            .or_else(|| (self.own.iter()).position(|(_, line)| line.trim_start().starts_with('/')));
        at.and_then(|at| self.own.remove(at)).is_some()
    }
}

#[cfg(test)]
mod tests;
