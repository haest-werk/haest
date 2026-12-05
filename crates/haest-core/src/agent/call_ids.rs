//! In a durable run, each tool call's id is its own: a call's records and
//! effect key are kept under it. The id is given as the call's start
//! streams, so a host hears of the call under the id it keeps.

use std::collections::HashSet;

use crate::{
    messages::{AssistantMessage, AssistantPart, Message},
    run::ToolRecord,
};

/// The ids a durable run's calls have had: the ones it recorded for before
/// a resume, and every one it gave since. History alone is not enough: a
/// compaction summarises earlier calls away, and their records stay.
#[derive(Debug, Default)]
pub(super) struct CallIds {
    had: HashSet<String>,
    /// The streaming answer's calls so far, as their starts came: the
    /// provider's id and the one given.
    started: Vec<(String, String)>,
}

impl CallIds {
    /// The ids a resumed run used before: every call it recorded for.
    pub(super) fn of(records: &[ToolRecord]) -> Self {
        Self {
            had: records.iter().map(|r| r.call_id.clone()).collect(),
            started: Vec::new(),
        }
    }

    /// An answer is about to stream after `history`: its calls' ids are
    /// taken.
    pub(super) fn answering(&mut self, history: &[Message]) {
        let in_history = (history.iter())
            .filter_map(|m| match m {
                Message::Assistant(a) => Some(a.tool_calls().map(|c| c.id.clone())),
                _ => None,
            })
            .flatten();
        self.had.extend(in_history);
        self.started.clear();
    }

    /// The id of a call whose start streams under the provider's `id`. A
    /// provider that numbers its calls per answer (`call_0` in every one)
    /// repeats ids, so an id an earlier call of the run or of the history
    /// has is made unique with a suffix (`call_0-2`).
    pub(super) fn start(&mut self, id: String) -> String {
        let given = self.give(&id);
        self.started.push((id, given.clone()));
        given
    }

    /// `msg`'s calls under the ids their starts were given (two under one
    /// provider id in the order they started); a call whose start did not
    /// stream gets one of its own now. The model reads the given ids from
    /// then on.
    pub(super) fn unique(&mut self, msg: &mut AssistantMessage) {
        let mut started = std::mem::take(&mut self.started);
        for part in &mut msg.content {
            let AssistantPart::ToolCall(call) = part else {
                continue;
            };
            call.id = match started.iter().position(|(id, _)| *id == call.id) {
                Some(at) => started.remove(at).1,
                None => self.give(&call.id),
            };
        }
    }

    /// `id`, or `id` with the first suffix no call has had.
    fn give(&mut self, id: &str) -> String {
        if self.had.insert(id.to_string()) {
            return id.to_string();
        }
        let free = (2..)
            .map(|n| format!("{id}-{n}"))
            .find(|id| !self.had.contains(id))
            .expect("an unbounded range has a free id");
        self.had.insert(free.clone());
        free
    }
}
