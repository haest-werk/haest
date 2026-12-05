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
    pub(super) fn answer(&mut self) -> AnswerIds<'_> {
        AnswerIds {
            ids: self,
            started: Vec::new(),
        }
    }

    /// `id`, or `id` with the first suffix no call has had.
    fn give(&mut self, id: &str) -> String {
        let given = if self.0.contains(id) {
            (2..)
                .map(|n| format!("{id}-{n}"))
                .find(|free| !self.0.contains(free))
                .expect("an unbounded range has a free id")
        } else {
            id.to_string()
        };
        self.0.insert(given.clone());
        given
    }
}

/// One answer's calls as it streams ([`CallIds::answer`]).
pub(super) struct AnswerIds<'a> {
    ids: &'a mut CallIds,
    /// Each call's start so far, in the order the starts came.
    started: Vec<Started>,
}

/// A call's start: the provider's id and tool name, and the id given.
struct Started {
    id: String,
    name: String,
    given: String,
}

impl AnswerIds<'_> {
    /// The id of a call of `name` whose start streams under the provider's
    /// `id`: that id, or that id made unique.
    pub(super) fn start(&mut self, id: String, name: &str) -> String {
        let given = self.ids.give(&id);
        let name = name.to_string();
        self.started.push(Started {
            id,
            name,
            given: given.clone(),
        });
        given
    }

    /// `msg`'s calls under the ids their starts were given. Two starts
    /// under one provider id are told apart by their tool, then by the
    /// order they came in: a provider may stream a later call's start first
    /// (Chat Completions orders the answer by index), or name the tool only
    /// after the start. A call whose start did not stream gets an id of
    /// its own now.
    pub(super) fn finish(mut self, msg: &mut AssistantMessage) {
        for part in &mut msg.content {
            let AssistantPart::ToolCall(call) = part else {
                continue;
            };
            let same_id = |s: &Started| s.id == call.id;
            let at = (self.started.iter())
                .position(|s| same_id(s) && s.name == call.name)
                .or_else(|| self.started.iter().position(same_id));
            call.id = match at {
                Some(at) => self.started.remove(at).given,
                None => self.ids.give(&call.id),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::testing::tool_answer;

    /// The calls' `(tool, id)` in `msg`, in order.
    fn calls(msg: &AssistantMessage) -> Vec<(&str, &str)> {
        let calls = msg.tool_calls();
        calls.map(|c| (c.name.as_str(), c.id.as_str())).collect()
    }

    /// Two calls under one provider id whose starts came in the other
    /// order than the answer holds them: each keeps the id its own start
    /// was given, found by its tool.
    #[test]
    fn two_starts_under_one_id_are_told_apart_by_their_tool() {
        let mut ids = CallIds::default();
        let mut answer = ids.answer();
        let b = answer.start("call_0".into(), "B");
        let a = answer.start("call_0".into(), "A");
        let mut msg = tool_answer(&[("call_0", "A", json!({})), ("call_0", "B", json!({}))]);
        answer.finish(&mut msg);
        assert_eq!(calls(&msg), [("A", a.as_str()), ("B", b.as_str())]);
        assert_ne!(a, b);
    }

    /// A start streamed before its tool's name was known is found by its
    /// id and its place among the starts under that id.
    #[test]
    fn a_start_without_its_tool_is_found_by_its_order() {
        let mut ids = CallIds::default();
        let mut answer = ids.answer();
        let first = answer.start("call_0".into(), "");
        let second = answer.start("call_0".into(), "");
        let mut msg = tool_answer(&[("call_0", "A", json!({})), ("call_0", "B", json!({}))]);
        answer.finish(&mut msg);
        let want = [("A", first.as_str()), ("B", second.as_str())];
        assert_eq!(calls(&msg), want);
    }
}
