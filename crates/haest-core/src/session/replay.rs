//! Rebuilding a session from its file: [`replay`].

use std::collections::HashSet;

use serde_json::Value;

use super::{
    EffortChange, KINDS, MessageNumbers, SessionRecord, compaction_summary_message, live_lines,
};
use crate::{
    ledger::LedgerSnapshot,
    messages::{Message, ToolCall, ToolResultMessage, has_variant, left_out_calls},
    task_board::Task,
};

/// A session rebuilt from its file ([`replay`]): what a resumed conversation
/// starts from.
///
/// A host restores each part where it lives: the messages as the new agent's
/// history ([`AgentOptions`](crate::AgentOptions)), `ledger` into its
/// [`Ledger`](crate::ledger::Ledger), `tasks` into its
/// [`TaskBoard`](crate::task_board::TaskBoard) (`restore` on both), and the
/// model and effort as the conversation's settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReplayedSession {
    /// The history, compactions applied, every unanswered tool call answered
    /// as interrupted, and every tool result without its call dropped.
    pub messages: Vec<Message>,
    /// The last model spec a config record named.
    pub model_spec: Option<String>,
    /// What the config records did to the effort, the last that changed it
    /// winning: [`EffortChange::Unchanged`] when none did.
    pub effort: EffortChange,
    /// The last ledger record; None when there was none.
    pub ledger: Option<LedgerSnapshot>,
    /// The last task list; None when there was none.
    pub tasks: Option<Vec<Task>>,
    /// Lines that are not a record (a torn final line from a crash mid-write),
    /// records of a kind haest knows that do not parse, and tool results
    /// dropped because the answer with their call was lost ([`replay`]).
    /// What a newer haest wrote that this one leaves out on purpose is not
    /// counted: a message of a role it added, a part of a type it added, the
    /// result of such a part's call.
    pub corrupt_lines: usize,
    /// The highest number a message of the file has, the ones a rewind
    /// dropped too: the next message appended takes this plus 1
    /// ([`rewind_point`](super::rewind_point)).
    pub numbered: u64,
    /// The file's messages still in force, by number: which of
    /// [`messages`](Self::messages) has which ([`MessageNumbers::of`]).
    pub numbers: MessageNumbers,
}

/// One line: a record, a line that is someone else's or a newer haest's
/// (skipped), or garbage (counted).
pub(crate) enum Line {
    Record(Box<SessionRecord>),
    Foreign,
    Corrupt,
}

/// A line read as JSON (None: it is not JSON), as a [`Line`]. A `message`
/// record of a role a newer haest added is foreign, as a record of a kind
/// haest does not know is: left out on purpose, never counted as corrupt.
pub(crate) fn line_of(value: Option<Value>) -> Line {
    let Some(Value::Object(obj)) = value else {
        return Line::Corrupt;
    };
    let kind = obj.get("type").and_then(Value::as_str);
    if !kind.is_some_and(|t| KINDS.contains(&t)) {
        return Line::Foreign;
    }
    let role = (kind == Some("message"))
        .then(|| obj.get("message")?.get("role")?.as_str().map(String::from))
        .flatten();
    match serde_json::from_value(Value::Object(obj)) {
        Ok(r) => Line::Record(Box::new(r)),
        Err(_) if role.is_some_and(|r| !has_variant::<Message>("role", &r)) => Line::Foreign,
        Err(_) => Line::Corrupt,
    }
}

/// The calls among answers' parts that this haest leaves out (of a `type` a
/// newer haest added), by id, as a file's lines name them: each one's
/// result is left out with it on purpose, and never counted as corrupt
/// ([`ReplayedSession::corrupt_lines`]).
#[derive(Debug, Default)]
pub(crate) struct NewerCalls(HashSet<String>);

impl NewerCalls {
    /// Note the left-out calls of `line`, a line read as JSON.
    pub(crate) fn note(&mut self, line: Option<&Value>) {
        self.0
            .extend(line.into_iter().flat_map(left_out_calls).map(String::from));
    }

    /// Whether `record` is the result of a call left out.
    pub(crate) fn answered_by(&self, record: &SessionRecord) -> bool {
        matches!(record, SessionRecord::Message { message: Message::Tool(r), .. }
            if self.0.contains(&r.tool_call_id))
    }

    /// `raw`, one line of a file, as a [`Line`], its left-out calls noted;
    /// the result of one is foreign.
    pub(crate) fn line(&mut self, raw: &str) -> Line {
        let value = serde_json::from_str(raw).ok();
        self.note(value.as_ref());
        match line_of(value) {
            Line::Record(r) if self.answered_by(&r) => Line::Foreign,
            line => line,
        }
    }
}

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
/// answers no call of the answer it follows is dropped. A tool change goes
/// right before the next answer that says something
/// ([`says_something`](crate::messages::AssistantMessage::says_something)):
/// one a newer haest recorded with
/// an answer this haest reads as empty would else sit right before the next
/// user message, as providers skip an empty answer. With no such answer
/// after it, the change is left out, and the next request that ends on a
/// user or tool message sends it again, as it sends a change made after a
/// turn ends. Never written: the
/// file keeps what happened and every replay makes the same repair, so a
/// resumed conversation's history -- what a later compaction counted its tail
/// on -- is rebuilt exactly.
pub(crate) fn answer_interrupted(messages: Vec<Message>) -> Repaired {
    repair(messages, false)
}

/// `messages` with the calls of the last answer that have no result taken
/// out as pending, in call order, when only results follow that answer (a
/// turn that stopped mid-tool); every other call without a result, and every
/// result without a call, is repaired as [`answer_interrupted`] repairs it.
///
/// A durable run's replay resumes the pending calls; a turn that starts
/// answers them as interrupted, after the results already there.
pub(crate) fn split_pending(messages: Vec<Message>) -> Repaired {
    repair(messages, true)
}

/// [`answer_interrupted`]'s repair; with `leave_pending`, [`split_pending`]'s.
fn repair(messages: Vec<Message>, leave_pending: bool) -> Repaired {
    let mut out = Repaired {
        messages: Vec::with_capacity(messages.len()),
        pending: Vec::new(),
        dropped: 0,
    };
    // Tool changes waiting for the answer that says something.
    let mut changes = Vec::new();
    let mut rest = messages.into_iter().peekable();
    while let Some(m) = rest.next() {
        let calls: Vec<ToolCall> = match &m {
            Message::Assistant(a) => {
                if a.says_something() {
                    out.messages.append(&mut changes);
                }
                a.tool_calls().cloned().collect()
            }
            Message::ToolChange(_) => {
                changes.push(m);
                continue;
            }
            Message::User(_) => {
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
        if leave_pending && rest.peek().is_none() {
            out.pending = unanswered.collect();
        } else {
            let answers = unanswered.map(|c| Message::Tool(interrupted(c)));
            out.messages.extend(answers);
        }
    }
    out
}

fn apply(s: &mut ReplayedSession, r: SessionRecord) {
    match r {
        SessionRecord::Header { .. } => {}
        SessionRecord::Message { message, .. } => s.messages.push(message),
        SessionRecord::Compaction {
            summary,
            kept,
            held_open,
            ..
        } => {
            s.corrupt_lines += compact(&mut s.messages, &summary, kept, held_open);
        }
        SessionRecord::Config {
            model_spec: model,
            effort,
            ..
        } => {
            if let Some(m) = model.filter(|m| !m.is_empty()) {
                s.model_spec = Some(m);
            }
            if !effort.is_unchanged() {
                s.effort = effort;
            }
        }
        SessionRecord::Ledger { ledger, .. } => s.ledger = Some(ledger),
        SessionRecord::Tasks { tasks, .. } => s.tasks = Some(tasks),
        // What a rewind dropped is gone from the lines already (live_lines).
        SessionRecord::Rewind { .. } => {}
        // A durable run's own records (crate::run): the conversation is in its messages.
        SessionRecord::Run { .. }
        | SessionRecord::Turn { .. }
        | SessionRecord::RunEnd { .. }
        | SessionRecord::ToolState { .. } => {}
    }
}

/// A compaction record: keep the `kept` latest messages behind the summary,
/// as [`summarized`] keeps them, after the repair the live history had:
/// calls with no result answered as interrupted ([`answer_interrupted`], as
/// a resume answered them in memory), or, when the record says they were
/// `held_open` (a durable run waits on them, `Agent::hold_open_calls`), the
/// last answer's left open ([`split_pending`]). Returns how many results
/// that dropped.
pub(crate) fn compact(
    messages: &mut Vec<Message>,
    summary: &str,
    kept: usize,
    held_open: bool,
) -> usize {
    let messages_now = std::mem::take(messages);
    let repaired = if held_open {
        split_pending(messages_now)
    } else {
        answer_interrupted(messages_now)
    };
    *messages = repaired.messages;
    let from = messages.len().saturating_sub(kept);
    summarized(messages, from, summary);
    repaired.dropped
}

/// `messages` compacted: the ones before `cut` become the summary message
/// ([`compaction_summary_message`]), and the tool changes among the rest
/// are dropped, since a compaction starts the tools' baseline over
/// ([`ToolChangeMessage`](crate::messages::ToolChangeMessage)). Live
/// compaction and [`replay`] both do it here, so a resumed history matches
/// the one the agent had.
pub(crate) fn summarized(messages: &mut Vec<Message>, cut: usize, summary: &str) {
    messages.splice(..cut, [compaction_summary_message(summary)]);
    messages.retain(|m| !matches!(m, Message::ToolChange(_)));
}

/// Rebuild a session from a file's text. Split on '\n' only: U+2028/2029 are
/// legal inside JSON strings and must not end a line. Never fails.
///
/// Blank lines and records of a kind haest does not know are skipped; a line
/// that is not JSON, or a known record that does not parse, is counted in
/// [`ReplayedSession::corrupt_lines`]. What a newer haest wrote that this one
/// leaves out on purpose is skipped too, never counted: a message of a role
/// it added, a part of an answer of a type it added (left out of its
/// message), and the result of such a part's call. A compaction keeps its
/// `kept` latest messages behind the summary. Config, ledger and tasks: the
/// last one wins.
///
/// A tool call left without a result (the process was killed mid-tool) comes
/// back answered with an error saying it was interrupted and may or may not
/// have run: every provider refuses a call with no result. A tool result
/// whose call is not in the answer it follows (that answer's record was
/// lost, as a full disk loses one) is dropped and counted in
/// `corrupt_lines`: every provider refuses a result with no call. The repair
/// is never written, so every replay of the same file gives the same history.
///
/// A `rewind` record drops the messages written before it whose number is
/// past the one it names, and the compactions written after that message.
pub fn replay(text: &str) -> ReplayedSession {
    let live = live_lines(text);
    let mut s = ReplayedSession {
        numbered: live.numbered,
        ..ReplayedSession::default()
    };
    for (at, line) in live.lines {
        match line {
            // A newer haest's call's result: left out with its call.
            Line::Record(r) if live.newer.answered_by(&r) => {}
            Line::Record(r) => {
                if let SessionRecord::Message { message, .. } = &*r {
                    s.numbers.push(at, message);
                }
                apply(&mut s, *r);
            }
            Line::Foreign => {}
            // A torn final line from a crash mid-write is expected; count it, keep going.
            Line::Corrupt => s.corrupt_lines += 1,
        }
    }
    let repaired = answer_interrupted(s.messages);
    s.messages = repaired.messages;
    s.corrupt_lines += repaired.dropped;
    s
}
