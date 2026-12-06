//! A durable run kept in a session file, beside the conversation's own
//! records: [`replay_session_run`], [`last_session_run`].

use super::{ReplayedRun, RunEnd, RunKey};
use crate::{
    messages::{Message, StopReason},
    session::{Line, SessionRecord, answer_interrupted, compact, live_lines, split_pending},
};

/// The durable run `key` as a session file holds it: its `run`, `turn` and
/// `run_end` records beside the conversation's own `message` records, which
/// are also the run's (the host writes every message once, through
/// [`AgentHooks::on_message`](crate::AgentHooks::on_message)). None when the
/// file has no `run` record for `key`.
///
/// Unlike [`replay_run`](super::replay_run), which reads a log of one run
/// alone, the run's place in the history comes from the file itself:
/// [`ReplayedRun::base`] is how many messages the conversation, as
/// [`replay`](crate::session::replay) rebuilds it, held when the run
/// started, and the run's messages are the ones after it. A compaction
/// during the run keeps that true: when it summarised the run's first
/// messages, the run's messages are everything it kept (base 1, after the
/// summary). The run ends where another key's `run` record starts.
///
/// A run that stopped with its last answer's calls unanswered, which a
/// turn outside any run then went past (a user message right after them:
/// the host ran that turn with durable runs off), ended there: its
/// [`end`](ReplayedRun::end) is an abort ([`StopReason::Aborted`], the
/// last answer's text, the spend its last `turn` record counted), worked
/// out, not written, so a resume never goes on with it, and the messages
/// after are not its own.
///
/// # Examples
///
/// ```
/// use haest_core::run::{RunKey, replay_session_run};
///
/// let file = [
///     r#"{"type":"header","v":1,"sessionId":"s1","conversationId":"s1","cwd":"/p","createdAt":"2026-11-10T08:30:00.000Z"}"#,
///     r#"{"type":"message","t":1,"message":{"role":"user","content":"earlier"}}"#,
///     r#"{"type":"run","t":2,"key":"s1/2","inputHash":"0f","base":1}"#,
///     r#"{"type":"message","t":3,"message":{"role":"user","content":"go"}}"#,
/// ]
/// .join("\n");
///
/// let run = replay_session_run(&file, &RunKey::new("s1/2")).ok_or("no run")?;
/// assert_eq!((run.base, run.messages.len(), run.end.is_none()), (1, 1, true));
/// assert!(replay_session_run(&file, &RunKey::new("s1/3")).is_none());
/// # Ok::<(), &'static str>(())
/// ```
pub fn replay_session_run(text: &str, key: &RunKey) -> Option<ReplayedRun> {
    Found::of(text, |k| k == key)
}

/// The last durable run in a session file, ended or not, as
/// [`replay_session_run`] rebuilds it; None when the file has no `run`
/// record. A host resuming a session goes on with it when it never ended.
///
/// ```
/// use haest_core::run::last_session_run;
///
/// let file = [
///     r#"{"type":"run","t":1,"key":"s1/1","inputHash":"0f","base":0}"#,
///     r#"{"type":"message","t":2,"message":{"role":"user","content":"go"}}"#,
///     r#"{"type":"run_end","t":3,"key":"s1/1","stopReason":"end_turn","text":"done"}"#,
///     r#"{"type":"run","t":4,"key":"s1/2","inputHash":"1e","base":1}"#,
/// ]
/// .join("\n");
///
/// let last = last_session_run(&file).ok_or("no run")?;
/// assert_eq!(last.key.as_str(), "s1/2");
/// assert!(last.end.is_none());
/// # Ok::<(), &'static str>(())
/// ```
pub fn last_session_run(text: &str) -> Option<ReplayedRun> {
    Found::of(text, |_| true)
}

/// The run found so far, and the conversation around it.
#[derive(Default)]
struct Found {
    /// The conversation's messages, compactions applied.
    messages: Vec<Message>,
    run: Option<ReplayedRun>,
    /// Where the run's messages start in `messages`, while no other run has
    /// started since; None once one has (the run's messages are then set).
    from: Option<usize>,
    corrupt: usize,
}

impl Found {
    /// The last run of `text` whose key is `wanted`.
    fn of(text: &str, wanted: impl Fn(&RunKey) -> bool) -> Option<ReplayedRun> {
        let mut found = Found::default();
        // What a rewind dropped is not the conversation's, as replay has it.
        for (_, line) in live_lines(text).lines {
            match line {
                Line::Record(r) => found.apply(*r, &wanted),
                Line::Foreign => {}
                Line::Corrupt => found.corrupt += 1,
            }
        }
        found.finish()
    }

    fn apply(&mut self, record: SessionRecord, wanted: &impl Fn(&RunKey) -> bool) {
        match record {
            SessionRecord::Run {
                key, input_hash, ..
            } => {
                self.close();
                // What came before is the history as replay rebuilds it: a
                // call left with no result (a plain turn killed mid-tool)
                // is answered as interrupted, so the base counts it too (a
                // result it drops is the conversation's to count, as replay
                // does).
                self.messages = answer_interrupted(std::mem::take(&mut self.messages)).messages;
                if wanted(&key) {
                    let base = self.messages.len();
                    self.run = Some(ReplayedRun::started(key, input_hash, base));
                    self.from = Some(base);
                }
            }
            SessionRecord::Message { message, .. } => {
                if matches!(message, Message::User(_)) && self.stopped_short() {
                    self.gone_past();
                }
                self.messages.push(message);
            }
            SessionRecord::Compaction {
                summary,
                kept,
                held_open,
                ..
            } => self.rebased(|messages| compact(messages, &summary, kept, held_open)),
            SessionRecord::History { messages, .. } => self.rebased(|history| {
                *history = messages;
                0
            }),
            // A rewind is the human's, between turns, and never cuts from
            // under an open turn: a run still open here was gone past (by
            // a turn the rewind may have dropped) and ended where it stopped.
            SessionRecord::Rewind { .. } => {
                if self.run.as_ref().is_some_and(|run| run.end.is_none()) && self.from.is_some() {
                    self.gone_past();
                }
            }
            other => {
                if self.from.is_some()
                    && let Some(run) = self.run.as_mut()
                {
                    run.apply(other);
                }
            }
        }
    }

    /// Whether the open run's last answer has calls with no result: its
    /// own next message would be their results, never a user message.
    fn stopped_short(&self) -> bool {
        let Some(from) = self.from else {
            return false;
        };
        let ours = self.messages[from..].to_vec();
        !split_pending(ours).pending.is_empty()
    }

    /// A turn outside any run went past the open run: it ended where it
    /// stopped ([`replay_session_run`]).
    fn gone_past(&mut self) {
        self.close();
        if let Some(run) = self.run.as_mut() {
            let text = (run.messages.iter().rev())
                .find_map(|m| match m {
                    Message::Assistant(a) => Some(a.text()),
                    _ => None,
                })
                .unwrap_or_default();
            run.end = Some(RunEnd {
                stop_reason: StopReason::Aborted,
                error: None,
                text,
                usage: run
                    .turn
                    .as_ref()
                    .map(|t| t.usage.clone())
                    .unwrap_or_default(),
                limit: None,
            });
        }
    }

    /// Another run starts: the run found so far, if it is still open, ends here.
    fn close(&mut self) {
        if let (Some(from), Some(run)) = (self.from.take(), self.run.as_mut()) {
            run.messages = self.messages[from..].to_vec();
        }
    }

    /// A compaction or a history edit: the conversation's messages replaced
    /// by `replace` (which returns the results it dropped), and the open
    /// run's start moved to where its messages are now. When some of them
    /// are gone (summarised, or edited), the run starts after the first
    /// message: a resume rebuilds the same history from either side of it.
    fn rebased(&mut self, replace: impl FnOnce(&mut Vec<Message>) -> usize) {
        let ours: Option<Vec<Message>> = self.from.map(|from| {
            self.messages[from..]
                .iter()
                .filter(|m| !matches!(m, Message::ToolChange(_)))
                .cloned()
                .collect()
        });
        self.corrupt += replace(&mut self.messages);
        if let (Some(ours), Some(run)) = (ours, self.run.as_mut()) {
            let len = self.messages.len();
            // Every message of the run survived: they are the last ones.
            let whole = ours.len() < len && self.messages[len - ours.len()..] == ours[..];
            let from = if whole { len - ours.len() } else { 1.min(len) };
            run.base = from;
            self.from = Some(from);
        }
    }

    fn finish(mut self) -> Option<ReplayedRun> {
        self.close();
        let mut run = self.run?;
        run.settle();
        run.corrupt_lines += self.corrupt;
        Some(run)
    }
}
