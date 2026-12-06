//! An edit the API rejects (Freehand's revert): the history from before an
//! edit is kept until a model call with the edit is answered. When the API
//! refuses that call as malformed (a 400), the history before it comes back
//! at the next call, with what came since: sent again unchanged, every call
//! after would fail the same way.
//!
//! The failed call ends the turn (no hook sees it but
//! [`on_message`](haest_core::AgentHooks::on_message)), so the history comes
//! back at the next model call: the human's next message.

use haest_core::{
    Agent, AssistantMessage, ErrorKind, Message, StopReason, now_ms, session::SessionRecord,
};

use super::{FileState, RuntimeHooks, file_bytes, hash_of, held};

/// The most of the API's error the model is told.
const MAX_ERROR: usize = 1000;

/// An edit taken, until a model call with it is answered.
pub(super) struct Pending {
    /// Main's history before the edit (before every edit still waiting).
    before: Vec<Message>,
    /// How many messages the edited history had, and the hash of its file
    /// bytes: what must still head the history to undo it.
    len: usize,
    hash: u64,
    /// What the API said when it refused a call with the edit.
    pub(super) rejected: Option<String>,
}

impl Pending {
    /// The history before the edit, then what came after the edited one in
    /// `history`; None when that no longer heads `history` (replaced since).
    pub(super) fn undone(&self, history: &[Message]) -> Option<Vec<Message>> {
        let head = history.get(..self.len)?;
        let after = &history[self.len..];
        (hash_of(&file_bytes(head)) == self.hash).then(|| [&self.before[..], after].concat())
    }
}

impl FileState {
    /// `edited` taken in place of `history`: kept until a call with it is
    /// answered. An edit taken while an earlier one still waits keeps the
    /// history from before both.
    pub(super) fn taken(&mut self, history: &[Message], edited: &[Message]) {
        let before = (self.pending.as_ref())
            .and_then(|p| p.undone(history))
            .unwrap_or_else(|| history.to_vec());
        self.pending = Some(Pending {
            before,
            len: edited.len(),
            hash: hash_of(&file_bytes(edited)),
            rejected: None,
        });
    }

    /// Main's `answer` landed: one that came back ends the wait, one the
    /// API refused as malformed marks the edit rejected. Whether it was
    /// rejected just now.
    pub(super) fn answered(&mut self, answer: &AssistantMessage) -> bool {
        let Some(pending) = &mut self.pending else {
            return false;
        };
        match answer.stop_reason {
            StopReason::Error if answer.error_kind == Some(ErrorKind::InvalidRequest) => {
                let why = answer.error_message.as_deref().unwrap_or("no reason given");
                pending.rejected = Some(cut(why).to_string());
                true
            }
            // Not the edit's doing (a rate limit, the network, the human).
            StopReason::Error | StopReason::Aborted => false,
            _ => {
                self.pending = None;
                false
            }
        }
    }
}

/// `text`'s first [`MAX_ERROR`] characters.
fn cut(text: &str) -> &str {
    text.char_indices()
        .nth(MAX_ERROR)
        .map_or(text, |(at, _)| &text[..at])
}

impl RuntimeHooks {
    /// Main's `answer` landed: a call with an edit the API refused as
    /// malformed is told to the human.
    pub(in crate::hooks) fn history_answered(&self, answer: &AssistantMessage) {
        let Some(file) = &self.0.history else {
            return;
        };
        if held(&file.state).answered(answer) {
            self.info(
                "The API rejected the model's edit of its history file: the history from before it comes back at the next model call.",
            );
        }
    }

    /// After the API rejected an edit: main's history from before it, then
    /// what came since, the session file recording it and the model told
    /// why. Whether it came back.
    pub(in crate::hooks) fn restore_rejected(&self, agent: &mut Agent) -> bool {
        let Some(file) = &self.0.history else {
            return false;
        };
        let history = {
            let mut state = held(&file.state);
            if !(state.pending.as_ref()).is_some_and(|p| p.rejected.is_some()) {
                return false;
            }
            let Some(pending) = state.pending.take() else {
                return false;
            };
            let Some(history) = pending.undone(agent.history()) else {
                return false;
            };
            let why = pending.rejected.unwrap_or_default();
            state.lines.push(format!(
                "[haest] the API rejected your edited history file ({why}); the last accepted history was restored."
            ));
            history
        };
        self.append(&SessionRecord::History {
            t: now_ms(),
            messages: history.clone(),
        });
        agent.replace_history(history);
        true
    }
}
