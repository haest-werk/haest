//! What the running turn is doing, read from its events alone: working
//! between steps, the model thinking, its answer streaming, or a tool call
//! being written and then run. The spinner draws it; a full-screen view
//! could draw the same, so it knows nothing of how it is drawn.

use std::time::Instant;

use haest::LoopEvent;

use super::call::call_summary;

/// What the turn is doing now, and since when.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Phase {
    pub(super) doing: Doing,
    /// When it started: for a tool call that runs, when its batch did, the
    /// moment its result's duration counts from.
    pub(super) since: Instant,
}

/// The kinds of work a turn shows.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Doing {
    /// The turn runs, and neither a model call nor a tool call shows it:
    /// before the first model call (an automatic compaction's summary, the
    /// hooks), between a batch's last result and the next call, after the
    /// last answer.
    Working,
    /// A model call went out and nothing of its answer has streamed, or
    /// only its thinking.
    Thinking,
    /// The answer's text streams.
    Answering,
    /// A tool call: while the model writes it, the tool's name; once it
    /// runs, the tool and the input that says what it does (`Bash cargo
    /// test`). The first of its batch without a result is the one shown.
    Tool(String),
}

impl Doing {
    /// What it is, in words: `thinking`, `Bash cargo test`. The spinner and
    /// the status reported to the terminal both say it.
    pub(super) fn words(&self) -> &str {
        match self {
            Self::Working => "working",
            Self::Thinking => "thinking",
            Self::Answering => "answering",
            Self::Tool(summary) => summary,
        }
    }
}

/// The running turn's [`Phase`], kept from its events
/// ([`TurnStatus::on`]). None outside a turn.
#[derive(Debug, Default)]
pub(super) struct TurnStatus {
    phase: Option<Phase>,
    /// The last answer's tool calls that have no result yet, in call order:
    /// (id, summary).
    pending: Vec<(String, String)>,
}

impl TurnStatus {
    /// What the turn is doing now.
    pub(super) fn phase(&self) -> Option<&Phase> {
        self.phase.as_ref()
    }

    /// `ev` arrived at `now`.
    pub(super) fn on(&mut self, ev: &LoopEvent, now: Instant) {
        match ev {
            // The turn's input, or steering between its steps.
            LoopEvent::User { .. } => self.keep(Doing::Working, now),
            LoopEvent::ModelStart { .. } => {
                self.pending.clear();
                self.start(Doing::Thinking, now);
            }
            LoopEvent::ThinkingDelta { .. } => self.keep(Doing::Thinking, now),
            LoopEvent::TextDelta { .. } => self.keep(Doing::Answering, now),
            LoopEvent::ToolCallStart { name, .. } => {
                self.start(Doing::Tool(name.clone()), now);
            }
            LoopEvent::Assistant { message } => {
                self.pending.clear();
                if message.error_message.is_none() {
                    let calls = message
                        .tool_calls()
                        .map(|c| (c.id.clone(), call_summary(c)));
                    self.pending.extend(calls);
                }
                self.next_call(now, now);
            }
            LoopEvent::ToolResult { call, .. } => {
                self.pending.retain(|(id, _)| *id != call.id);
                let batch = self.phase.as_ref().map_or(now, |p| p.since);
                self.next_call(batch, now);
            }
            LoopEvent::TurnEnd { .. } => {
                self.pending.clear();
                self.phase = None;
            }
            // The guard's nudges change nothing the turn does; a kind newer
            // than this terminal neither.
            _ => {}
        }
    }

    fn start(&mut self, doing: Doing, since: Instant) {
        self.phase = Some(Phase { doing, since });
    }

    /// `doing` from `now`, or since it started if it is what the turn does
    /// already.
    fn keep(&mut self, doing: Doing, now: Instant) {
        if self.phase.as_ref().is_none_or(|p| p.doing != doing) {
            self.start(doing, now);
        }
    }

    /// The first call without a result runs, counted from `batch` (its
    /// batch's start); with none, the turn works on from `now`.
    fn next_call(&mut self, batch: Instant, now: Instant) {
        match self.pending.first() {
            Some((_, summary)) => self.start(Doing::Tool(summary.clone()), batch),
            None => self.start(Doing::Working, now),
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
