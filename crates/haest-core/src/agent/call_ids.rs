//! Each tool call's id is its own in the conversation. A provider that
//! numbers its calls per answer (`call_0` in every one) repeats ids, so a
//! repeated one is renamed (`call_0-2`) as the call's start streams: a host
//! hears of every call under one id from its start on, a durable run keeps
//! its records and effect key under it, and the model reads it from then
//! on.

use std::collections::HashSet;

use crate::{
    messages::{AssistantMessage, AssistantPart, Message},
    run::ToolRecord,
};

/// Every id the agent's calls have had: the ones of each history it was
/// given, every one it gave since, and a resumed durable run's records.
/// What the history holds now is not enough: a compaction or a rewind drops
/// calls a host has already shown, and a durable run's records outlive
/// them.
#[derive(Debug, Default)]
pub(super) struct CallIds(HashSet<String>);

impl CallIds {
    /// The ids of `history`'s calls are taken.
    pub(super) fn saw(&mut self, history: &[Message]) {
        let calls = (history.iter())
            .filter_map(|m| match m {
                Message::Assistant(a) => Some(a.tool_calls().map(|c| c.id.clone())),
                _ => None,
            })
            .flatten();
        self.0.extend(calls);
    }

    /// The ids a resumed durable run recorded for are taken.
    pub(super) fn saw_records(&mut self, records: &[ToolRecord]) {
        self.0.extend(records.iter().map(|r| r.call_id.clone()));
    }

    /// The ids of one answer's calls, given as their starts stream.
    pub(super) fn answer(&mut self) -> Answer<'_> {
        Answer {
            ids: self,
            started: Vec::new(),
        }
    }

    /// `id`, or `id` with the first suffix no call has had.
    fn give(&mut self, id: &str) -> String {
        if self.0.insert(id.to_string()) {
            return id.to_string();
        }
        let free = (2..)
            .map(|n| format!("{id}-{n}"))
            .find(|id| !self.0.contains(id))
            .expect("an unbounded range has a free id");
        self.0.insert(free.clone());
        free
    }
}

/// One answer's calls as it streams ([`CallIds::answer`]).
pub(super) struct Answer<'a> {
    ids: &'a mut CallIds,
    /// Each call's start so far: the provider's id and the one given.
    started: Vec<(String, String)>,
}

impl Answer<'_> {
    /// The id of a call whose start streams under the provider's `id`:
    /// that id, or that id made unique.
    pub(super) fn start(&mut self, id: String) -> String {
        let given = self.ids.give(&id);
        self.started.push((id, given.clone()));
        given
    }

    /// `msg`'s calls under the ids their starts were given (two under one
    /// provider id in the order they started); a call whose start did not
    /// stream gets one of its own now.
    pub(super) fn finish(mut self, msg: &mut AssistantMessage) {
        for part in &mut msg.content {
            let AssistantPart::ToolCall(call) = part else {
                continue;
            };
            call.id = match self.started.iter().position(|(id, _)| *id == call.id) {
                Some(at) => self.started.remove(at).1,
                None => self.ids.give(&call.id),
            };
        }
    }
}
