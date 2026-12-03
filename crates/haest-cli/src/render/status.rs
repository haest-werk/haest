//! What the running turn is doing, read from its events alone: the model
//! thinking, its answer streaming, or a tool call being written and then
//! run. The spinner draws it; a full-screen view could draw the same, so it
//! knows nothing of how it is drawn.

use std::{collections::VecDeque, time::Instant};

use haest::LoopEvent;

use super::call::call_summary;

/// What the turn is doing now, and since when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Phase {
    pub(crate) doing: Doing,
    /// When it started: for a tool call that runs, when its batch did, the
    /// moment its result's duration counts from.
    pub(crate) since: Instant,
}

/// The kinds of work a turn shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Doing {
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

/// The running turn's [`Phase`], kept from its events
/// ([`TurnStatus::on`]). None outside a turn and between its steps.
#[derive(Debug, Default)]
pub(crate) struct TurnStatus {
    phase: Option<Phase>,
    /// The last answer's tool calls that have no result yet, in call order:
    /// (id, summary).
    pending: VecDeque<(String, String)>,
}

impl TurnStatus {
    /// What the turn is doing now.
    pub(crate) fn phase(&self) -> Option<&Phase> {
        self.phase.as_ref()
    }

    /// `ev` arrived at `now`.
    pub(crate) fn on(&mut self, ev: &LoopEvent, now: Instant) {
        match ev {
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
                self.next_call(now);
            }
            LoopEvent::ToolResult { call, .. } => {
                self.pending.retain(|(id, _)| *id != call.id);
                let since = self.phase.as_ref().map_or(now, |p| p.since);
                self.next_call(since);
            }
            LoopEvent::TurnEnd { .. } => {
                self.pending.clear();
                self.phase = None;
            }
            // Input entering history and the guard's nudges change nothing
            // the turn does; a kind newer than this terminal neither.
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

    /// The first call without a result runs, counted from `since` (its
    /// batch's start); with none, the turn is between steps.
    fn next_call(&mut self, since: Instant) {
        self.phase = self.pending.front().map(|(_, summary)| Phase {
            doing: Doing::Tool(summary.clone()),
            since,
        });
    }
}

#[cfg(test)]
pub(super) mod tests;
