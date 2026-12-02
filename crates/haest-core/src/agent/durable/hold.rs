//! The calls a waiting durable run leaves open, held open between turns:
//! a request outside the loop (a compaction's summary) reads them as still
//! open.

use std::borrow::Cow;

use crate::{
    agent::Agent,
    messages::{Message, ToolCall, ToolResultMessage},
    session::split_pending,
};

impl Agent {
    /// EXPERIMENTAL: hold the calls the last answer left open: between turns
    /// nothing answers them, so a compaction (the human's, or one before the
    /// prompt cache expires) leaves them open for the run that waits on them
    /// to answer when it goes on. Its summary request reads them as still
    /// open, in that request only. A durable run that ends
    /// [`Waiting`](crate::messages::StopReason::Waiting) holds them itself; a host that finds
    /// a waiting run in a new process (its session file read back) calls
    /// this before anything else runs. The next run, durable or not, or a
    /// [`replace_history`](Self::replace_history) lets go of them.
    pub fn hold_open_calls(&mut self) {
        self.holds_open = true;
    }

    /// EXPERIMENTAL: whether the calls the last answer left open are held
    /// open ([`hold_open_calls`](Self::hold_open_calls)).
    pub fn holds_open_calls(&self) -> bool {
        self.holds_open
    }

    /// The history as a request outside the loop sends it (a compaction's
    /// summary): a call held open answered, in this copy only, as still
    /// open, so every provider takes it.
    pub(crate) fn history_to_send(&self) -> Cow<'_, [Message]> {
        if !self.holds_open {
            return Cow::Borrowed(&self.history);
        }
        Cow::Owned(open_calls_answered(self.history.clone()))
    }
}

/// `messages` with the calls of the last answer that have no result answered,
/// in this copy only, as still open: what a request outside the loop sends
/// (a compaction's summary while a run waits, a side question while a turn
/// runs the calls), so every provider takes it.
pub(crate) fn open_calls_answered(messages: Vec<Message>) -> Vec<Message> {
    let repaired = split_pending(messages);
    let mut messages = repaired.messages;
    messages.extend(
        repaired
            .pending
            .into_iter()
            .map(|c| Message::Tool(still_open(c))),
    );
    messages
}

/// What a request outside the loop reads for a call held open: it has no
/// result yet.
fn still_open(call: ToolCall) -> ToolResultMessage {
    ToolResultMessage {
        tool_call_id: call.id,
        tool_name: call.name,
        content: STILL_OPEN.into(),
        is_error: false,
        media: Vec::new(),
    }
}

/// The text of [`still_open`].
pub(crate) const STILL_OPEN: &str =
    "No result yet: this call is still open, and the turn waits on it.";
