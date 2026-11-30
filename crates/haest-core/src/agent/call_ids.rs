//! In a durable run, each tool call's id is its own: a call's records and
//! effect key are kept under it.

use std::collections::HashSet;

use crate::{
    messages::{AssistantMessage, AssistantPart, Message},
    run::ToolRecord,
};

/// The ids a durable run's calls have had: the ones it recorded for before
/// a resume, and every one it gave since. History alone is not enough: a
/// compaction summarises earlier calls away, and their records stay.
#[derive(Debug, Default)]
pub(super) struct CallIds(HashSet<String>);

impl CallIds {
    /// The ids a resumed run used before: every call it recorded for.
    pub(super) fn of(records: &[ToolRecord]) -> Self {
        Self(records.iter().map(|r| r.call_id.clone()).collect())
    }

    /// `msg`'s calls, each with an id of its own. A provider that numbers
    /// its calls per answer (`call_0` in every one) repeats ids, so an id
    /// an earlier call of the run or of `history` has is made unique with a
    /// suffix (`call_0-2`). The model reads the new id from then on; a
    /// [`LoopEvent::ToolCallStart`](crate::LoopEvent::ToolCallStart)
    /// streamed before carried the provider's own.
    pub(super) fn unique(&mut self, msg: &mut AssistantMessage, history: &[Message]) {
        let in_history = (history.iter())
            .filter_map(|m| match m {
                Message::Assistant(a) => Some(a.tool_calls().map(|c| c.id.clone())),
                _ => None,
            })
            .flatten();
        self.0.extend(in_history);
        for part in &mut msg.content {
            let AssistantPart::ToolCall(call) = part else {
                continue;
            };
            if self.0.insert(call.id.clone()) {
                continue;
            }
            let free = (2..)
                .map(|n| format!("{}-{n}", call.id))
                .find(|id| !self.0.contains(id))
                .expect("an unbounded range has a free id");
            self.0.insert(free.clone());
            call.id = free;
        }
    }
}
