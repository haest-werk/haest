//! A history every provider takes: each tool call answered right after the
//! answer that made it, each result answering a call of the answer it
//! follows. [`answer_interrupted`] and [`split_pending`] repair one that is
//! not; [`check_pairs`] says how far one is from it.

use std::{collections::HashSet, fmt};

use crate::messages::{Message, ToolCall, ToolResultMessage};

/// The answer to a tool call that has no result because haest stopped mid-call.
pub(crate) const INTERRUPTED: &str =
    "Interrupted: haest stopped before this tool call returned, so it may or may not have run.";

/// `call` answered with the error saying it was interrupted ([`INTERRUPTED`]).
pub(crate) fn interrupted(call: ToolCall) -> ToolResultMessage {
    ToolResultMessage {
        tool_call_id: call.id,
        tool_name: call.name,
        content: INTERRUPTED.into(),
        is_error: true,
        media: Vec::new(),
    }
}

/// A history every provider takes, made by [`answer_interrupted`] or
/// [`split_pending`].
pub(crate) struct Repaired {
    /// The history, repaired.
    pub(crate) messages: Vec<Message>,
    /// The calls of the last answer that have no result, in call order, when
    /// only results follow that answer and [`split_pending`] made it; else
    /// none.
    pub(crate) pending: Vec<ToolCall>,
    /// Results dropped: the answer each follows has no call of its id.
    pub(crate) dropped: usize,
}

/// A log that ends mid-tool (the process was killed) holds calls with no
/// result, and one a full disk cut short can hold a result whose call never
/// landed: every provider refuses both. Each call with no result is answered
/// after its siblings' results with an error saying so, and each result that
/// answers no call of the answer it follows is dropped. Every other message
/// keeps its place, a tool change too: which answers a provider is sent,
/// and so where a change can go, is its converter's to say. Never written:
/// the file keeps what happened and every replay makes the same repair, so
/// a resumed conversation's history -- what a later compaction counted its
/// tail on -- is rebuilt exactly.
pub(crate) fn answer_interrupted(messages: Vec<Message>) -> Repaired {
    let mut out = Repaired {
        messages: Vec::with_capacity(messages.len()),
        pending: Vec::new(),
        dropped: 0,
    };
    let mut rest = messages.into_iter().peekable();
    while let Some(m) = rest.next() {
        let calls: Vec<ToolCall> = match &m {
            Message::Assistant(a) => a.tool_calls().cloned().collect(),
            Message::User(_) | Message::ToolChange(_) => {
                out.messages.push(m);
                continue;
            }
            // A result that follows no answer: its answer never landed.
            Message::Tool(_) => {
                out.dropped += 1;
                continue;
            }
        };
        out.messages.push(m);
        let mut answered = HashSet::new();
        while let Some(Message::Tool(r)) = rest.next_if(|m| matches!(m, Message::Tool(_))) {
            if calls.iter().any(|c| c.id == r.tool_call_id) {
                answered.insert(r.tool_call_id.clone());
                out.messages.push(Message::Tool(r));
            } else {
                out.dropped += 1;
            }
        }
        let unanswered = calls.into_iter().filter(|c| !answered.contains(&c.id));
        out.messages
            .extend(unanswered.map(|c| Message::Tool(interrupted(c))));
    }
    out
}

/// `messages` with the calls of the last answer that have no result taken
/// out as pending ([`pending_calls`]); every other call without a result,
/// and every result without a call, is repaired as [`answer_interrupted`]
/// repairs it.
///
/// A durable run's replay resumes the pending calls; a turn that starts
/// answers them as interrupted, after the results already there.
pub(crate) fn split_pending(messages: Vec<Message>) -> Repaired {
    let pending = pending_calls(&messages);
    let mut out = answer_interrupted(messages);
    let kept = out.messages.len() - pending.len();
    debug_assert!(
        (out.messages[kept..].iter().zip(&pending)).all(
            |(m, c)| matches!(m, Message::Tool(r) if r.tool_call_id == c.id && r.content == INTERRUPTED)
        ),
        "answer_interrupted adds the pending calls' answers last, in call order"
    );
    out.messages.truncate(kept);
    out.pending = pending;
    out
}

/// The calls of the last answer in `messages` that have no result, in call
/// order, when only results follow that answer (a turn that stopped
/// mid-tool): what [`split_pending`] takes out as pending, read in place.
pub(crate) fn pending_calls(messages: &[Message]) -> Vec<ToolCall> {
    let results = messages.iter().rev();
    let results = results
        .take_while(|m| matches!(m, Message::Tool(_)))
        .count();
    let (head, tail) = messages.split_at(messages.len() - results);
    let Some(Message::Assistant(answer)) = head.last() else {
        return Vec::new();
    };
    let answered = |c: &ToolCall| {
        (tail.iter()).any(|m| matches!(m, Message::Tool(r) if r.tool_call_id == c.id))
    };
    answer
        .tool_calls()
        .filter(|c| !answered(c))
        .cloned()
        .collect()
}

/// How far a history is from one every provider takes ([`check_pairs`]).
/// Its `Display` names each count that is not 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unpaired {
    /// Tool results that answer no call of the answer they follow.
    pub results: usize,
    /// Tool calls with no result among the results right after their answer.
    pub calls: usize,
}

impl fmt::Display for Unpaired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let results = (self.results > 0)
            .then(|| format!("{} tool result(s) answer no call before them", self.results));
        let calls = (self.calls > 0)
            .then(|| format!("{} tool call(s) have no result after them", self.calls));
        let said: Vec<String> = [results, calls].into_iter().flatten().collect();
        f.write_str(&said.join(", and "))
    }
}

impl std::error::Error for Unpaired {}

/// `messages` as they are, when every provider takes them: each tool result
/// answers a call of the answer it follows, and each call has its result
/// among the results right after its answer. Else how many of each are off,
/// as [`replay`](fn@crate::session::replay) would repair them.
///
/// # Errors
///
/// [`Unpaired`] when a repair would change the history.
pub fn check_pairs(messages: Vec<Message>) -> Result<Vec<Message>, Unpaired> {
    let before = messages.len();
    let repaired = answer_interrupted(messages);
    // A repair only drops results and adds answers: the count tells both.
    let calls = (repaired.messages.len() + repaired.dropped).saturating_sub(before);
    match (repaired.dropped, calls) {
        (0, 0) => Ok(repaired.messages),
        (results, calls) => Err(Unpaired { results, calls }),
    }
}
