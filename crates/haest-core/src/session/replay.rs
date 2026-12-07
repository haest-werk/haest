//! Rebuilding a session from its file: [`replay`].

use serde_json::Value;

use super::{
    EffortChange, KINDS, MessageNumbers, SessionRecord, answer_interrupted,
    compaction_summary_message, live_lines, split_pending,
};
use crate::{
    ledger::LedgerSnapshot,
    messages::{Message, Usage, has_variant},
    task_board::Task,
};

/// A session rebuilt from its file ([`replay`]): what a resumed conversation
/// starts from.
///
/// A host restores each part where it lives: the messages as the new agent's
/// history ([`AgentOptions`](crate::AgentOptions)), `ledger` into its
/// [`Ledger`](crate::ledger::Ledger), `tasks` into its
/// [`TaskBoard`](crate::task_board::TaskBoard) (`restore` on both), the
/// refused tools where its tools are answered, and the model and effort as
/// the conversation's settings.
///
/// haest may read more of a session in a minor release, so a host reads its
/// fields and builds one only from [`Default`].
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct ReplayedSession {
    /// The history, compactions and history edits applied, every unanswered
    /// tool call answered as interrupted, and every tool result without its
    /// call dropped.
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
    /// The tools the human refused, as the last `refused_tools` record
    /// named them (an empty list once every refusal was taken back); None
    /// when the file has no such record: a session that never refused a
    /// tool, or one written by a haest older than the record.
    pub refused_tools: Option<Vec<String>>,
    /// Lines that are not a record (a torn final line from a crash mid-write),
    /// records of a kind haest knows that do not parse, and tool results
    /// dropped because their call was lost: the answer with it, or the call,
    /// a part of a type a newer haest added ([`replay`]). So a count above 0
    /// may stand for a newer haest's lines, not a torn file. A message of a
    /// role a newer haest added is left out and not counted.
    pub corrupt_lines: usize,
    /// The highest number a message of the file has, the ones a rewind
    /// dropped too: the next message appended takes this plus 1
    /// ([`rewind_point`](super::rewind_point)).
    pub numbered: u64,
    /// The file's messages still in force, by number: which of
    /// [`messages`](Self::messages) has which ([`MessageNumbers::of`]).
    pub numbers: MessageNumbers,
    /// How many answers (model calls) the file holds: the ones a
    /// compaction, a history edit or a rewind dropped too.
    pub answer_count: u64,
    /// The tokens those answers used, summed: what the conversation spent
    /// in tokens, as [`ledger`](Self::ledger) is what it spent in dollars.
    pub answer_usage: Usage,
    /// When the session began, in ms since the epoch: the `t` of its first
    /// record that has one (the header has none). None when no record has.
    pub started_ms: Option<u64>,
}

/// One line: a record, a line that is someone else's or a newer haest's
/// (skipped), or garbage (counted).
pub(crate) enum Line {
    Record(Box<SessionRecord>),
    Foreign,
    Corrupt,
}

pub(crate) fn parse_line(line: &str) -> Line {
    line_of(serde_json::from_str(line).ok())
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
        SessionRecord::History { messages, .. } => s.messages = messages,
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
        SessionRecord::RefusedTools { tools, .. } => s.refused_tools = Some(tools),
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
/// [`ReplayedSession::corrupt_lines`]. A message of a role a newer haest
/// added is skipped too, never counted, and a part of an answer of a type it
/// added is left out of its message. A compaction keeps its `kept` latest
/// messages behind the summary; a history edit replaces every message before
/// it with its own, each media placeholder in it given the data of the
/// `message` record before it that holds that media (an edit that names
/// media none holds is counted in `corrupt_lines` and left out). Config,
/// ledger and tasks: the last one wins.
///
/// A tool call left without a result (the process was killed mid-tool) comes
/// back answered with an error saying it was interrupted and may or may not
/// have run: every provider refuses a call with no result. A tool result
/// whose call is not in the answer it follows (that answer's record was
/// lost, as a full disk loses one, or the call was a part a newer haest
/// added, left out) is dropped and counted in `corrupt_lines`: every
/// provider refuses a result with no call. Results are paired with the
/// answer they follow, never by id across the file: providers number calls
/// per answer, so ids repeat. The repair is never written, so every replay
/// of the same file gives the same history.
///
/// A `rewind` record drops the messages written before it whose number is
/// past the one it names, and the compactions and history edits written
/// after that message.
pub fn replay(text: &str) -> ReplayedSession {
    let live = live_lines(text);
    let mut s = ReplayedSession {
        numbered: live.numbered,
        answer_count: live.answer_count,
        answer_usage: live.answer_usage,
        started_ms: live.started_ms,
        ..ReplayedSession::default()
    };
    for (at, line) in live.lines {
        match line {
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
