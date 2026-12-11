//! Rebuilding a durable run from its records: [`replay_run`].

use super::{RunEnd, RunKey, ToolRecord, TurnState};
use crate::{
    messages::{Message, ToolCall},
    session::{Line, SessionRecord, compact, parse_line, split_pending},
};

/// A durable run rebuilt from its records ([`replay_run`]): what
/// [`Agent::run_durable`](crate::Agent::run_durable) resumes from, or returns.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayedRun {
    /// The run's key, from its `run` record.
    pub key: RunKey,
    /// The hash of the input the run started with.
    pub input_hash: String,
    /// How many messages the history held when the run started: the run's
    /// own messages come after them.
    pub base: usize,
    /// The run's own messages. The last answer's calls that have no result
    /// stay unanswered (they are [`pending`](Self::pending)); any other call
    /// without a result is answered as interrupted, and a result without its
    /// call dropped, as [`replay`](crate::session::replay) does.
    pub messages: Vec<Message>,
    /// The calls of the last answer that have no result, in call order.
    pub pending: Vec<ToolCall>,
    /// The last `turn` record: what the turn caps counted. None before the
    /// first one landed.
    pub turn: Option<TurnState>,
    /// What the run's tool calls recorded of their own state
    /// ([`Recorder`](super::Recorder)), in the order it was written. A
    /// resumed run hands each call's to its tool
    /// ([`Tool::on_resume_call`](crate::Tool::on_resume_call)).
    pub records: Vec<ToolRecord>,
    /// How the run ended; None for a run that never ended.
    pub end: Option<RunEnd>,
    /// Lines that are not a record (a torn final line from a crash
    /// mid-write), records of a kind haest knows that do not parse, and the
    /// run's tool results dropped because their call was lost, as
    /// [`ReplayedSession::corrupt_lines`] counts them: a count above 0 may
    /// stand for a newer haest's lines, not a torn file.
    ///
    /// [`ReplayedSession::corrupt_lines`]: crate::session::ReplayedSession::corrupt_lines
    pub corrupt_lines: usize,
}

impl ReplayedRun {
    pub(super) fn started(key: RunKey, input_hash: String, base: usize) -> Self {
        Self {
            key,
            input_hash,
            base,
            messages: Vec::new(),
            pending: Vec::new(),
            turn: None,
            records: Vec::new(),
            end: None,
            corrupt_lines: 0,
        }
    }

    pub(super) fn apply(&mut self, record: SessionRecord) {
        match record {
            SessionRecord::Message { message, .. } => self.messages.push(message),
            SessionRecord::Compaction {
                summary,
                kept,
                held_open,
                ..
            } => {
                self.corrupt_lines += compact(&mut self.messages, &summary, kept, held_open);
            }
            SessionRecord::Turn { state, .. } => self.turn = Some(state),
            SessionRecord::RunEnd { end, .. } => self.end = Some(end),
            SessionRecord::ToolState {
                t,
                key,
                call_id,
                state,
            } => self.records.push(ToolRecord {
                key,
                call_id,
                t,
                state,
            }),
            // Who the session is, its model, ledger, tasks and refused tools:
            // the host's, not the run's.
            // A rewind is the conversation's, applied before a run is read.
            // A history edit holds the conversation's whole history, not
            // the run's messages: a session file's reader takes it
            // (`replay_session_run`).
            SessionRecord::Header { .. }
            | SessionRecord::Config { .. }
            | SessionRecord::Ledger { .. }
            | SessionRecord::Tasks { .. }
            | SessionRecord::RefusedTools { .. }
            | SessionRecord::Run { .. }
            | SessionRecord::Rewind { .. }
            | SessionRecord::History { .. } => {}
        }
    }

    /// The last answer's unanswered calls become `pending`; every earlier
    /// call without a result is answered as interrupted, and every result
    /// without its call is dropped and counted.
    pub(super) fn settle(&mut self) {
        let repaired = split_pending(std::mem::take(&mut self.messages));
        (self.messages, self.pending) = (repaired.messages, repaired.pending);
        self.corrupt_lines += repaired.dropped;
    }
}

/// Rebuild a durable run from its records' text, one JSON record a line (a
/// session file, or what a [`RunStore`](super::RunStore) keeps). Never fails
/// on a bad line; None when no `run` record is there.
///
/// The run starts at the last `run` record: one written again after a start
/// whose records never landed starts it over. A record of a kind haest does
/// not know is skipped. Session records that are not the run's (the header,
/// config, ledger, tasks) are skipped too: they stay the host's.
///
/// # Examples
///
/// ```
/// use haest_core::run::replay_run;
///
/// let log = [
///     r#"{"type":"run","t":1,"key":"job-1","inputHash":"0f","base":0}"#,
///     r#"{"type":"message","t":2,"message":{"role":"user","content":"hi"}}"#,
///     r#"{"type":"run_end","t":3,"key":"job-1","stopReason":"end_turn","text":"hello"}"#,
/// ]
/// .join("\n");
///
/// let run = replay_run(&log).ok_or("no run in the log")?;
/// assert_eq!(run.key.as_str(), "job-1");
/// assert_eq!(run.end.ok_or("the run never ended")?.text, "hello");
/// assert!(replay_run("").is_none());
/// # Ok::<(), &'static str>(())
/// ```
pub fn replay_run(text: &str) -> Option<ReplayedRun> {
    let mut run: Option<ReplayedRun> = None;
    let mut corrupt = 0;
    for line in text.split('\n') {
        if line.trim().is_empty() {
            continue;
        }
        match parse_line(line) {
            Line::Record(r) => match *r {
                SessionRecord::Run {
                    key,
                    input_hash,
                    base,
                    ..
                } => run = Some(ReplayedRun::started(key, input_hash, base)),
                other => {
                    if let Some(run) = run.as_mut() {
                        run.apply(other);
                    }
                }
            },
            Line::Foreign => {}
            Line::Corrupt => corrupt += 1,
        }
    }
    let mut run = run?;
    run.settle();
    run.corrupt_lines += corrupt;
    Some(run)
}
