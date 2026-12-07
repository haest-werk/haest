//! What the conversation is doing, read from its stream: a turn from its
//! events (working between steps, the model thinking, its answer
//! streaming, a tool call being written and then run), and the human's
//! /compact from the status frames. The spinner draws it; a full-screen
//! view could draw the same, so it knows nothing of how it is drawn.

use std::time::Instant;

use haest::{
    LoopEvent, ToolCall,
    session::{Body, Frame},
    wire::{Outbound, State},
};

use super::call::call_summary;
use crate::place::Place;

/// What the turn is doing now, and since when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Phase {
    pub(super) doing: Doing,
    /// When it started: for a tool call that runs, when its batch did, the
    /// moment its result's duration counts from.
    pub(super) since: Instant,
}

impl Phase {
    /// It is the human's /compact, not a turn.
    pub(crate) fn compacting(&self) -> bool {
        self.doing == Doing::Compacting
    }
}

/// The kinds of work a turn shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Doing {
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
    /// A tool call: `name`, the tool; `summary`, while the model writes it
    /// the tool's name, once it runs the tool and the input that says what
    /// it does (`Bash cargo test`). The first of its batch without a result
    /// is the one shown.
    Tool { name: String, summary: String },
    /// The human's /compact runs: its summary call, which can take a
    /// minute, and nothing else would show it (no turn runs).
    Compacting,
}

impl Doing {
    /// What it is, in words, for the spinner: `thinking`, `Bash cargo test`.
    pub(super) fn words(&self) -> &str {
        match self {
            Self::Tool { summary, .. } => summary,
            _ => self.reported(),
        }
    }

    /// What the terminal is told it is: [`Self::words`], but a tool call is
    /// its tool's name alone (`Bash`). Its input may hold a token or a path,
    /// and a terminal may push the record to a phone.
    pub(super) fn reported(&self) -> &str {
        match self {
            Self::Working => "working",
            Self::Thinking => "thinking",
            Self::Answering => "answering",
            Self::Compacting => "compacting",
            Self::Tool { name, .. } => name,
        }
    }

    /// `call`, running, a path in its input named from `place`.
    fn runs(call: &ToolCall, place: Option<&Place>) -> Self {
        Self::Tool {
            name: call.name.clone(),
            summary: call_summary(call, place),
        }
    }
}

/// What runs now, as a [`Phase`], kept from the stream
/// ([`TurnStatus::on_frame`]): a turn, or the human's /compact. None while
/// neither runs.
#[derive(Debug, Clone, Default)]
pub(crate) struct TurnStatus {
    phase: Option<Phase>,
    /// The last answer's tool calls that have no result yet, in call order:
    /// (id, what running it is).
    pending: Vec<(String, Doing)>,
    /// Where haest works: a path is said from it.
    place: Option<Place>,
}

impl TurnStatus {
    /// A path is said from `place`.
    pub(crate) fn at(&mut self, place: Place) {
        self.place = Some(place);
    }

    /// What runs now: the turn's step, or the human's /compact.
    pub(crate) fn phase(&self) -> Option<&Phase> {
        self.phase.as_ref()
    }

    /// `frame` of the stream came at `now`: the conversation's own events
    /// move its turn ([`on`](Self::on)), its own status a compaction
    /// ([`on_state`](Self::on_state)); a subagent's frames and the rest
    /// change nothing here.
    pub(crate) fn on_frame(&mut self, frame: &Frame, now: Instant) {
        if !frame.path.is_main() {
            return;
        }
        match &frame.body {
            Body::Loop(ev) => self.on(ev, now),
            Body::Wire(Outbound::Status(s)) => self.on_state(s.state, now),
            _ => {}
        }
    }

    /// Main's `ev` arrived at `now`.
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
                let (name, summary) = (name.clone(), name.clone());
                self.start(Doing::Tool { name, summary }, now);
            }
            LoopEvent::Assistant { message } => {
                self.pending.clear();
                if message.error_message.is_none() {
                    let place = self.place.as_ref();
                    let calls = message
                        .tool_calls()
                        .map(|c| (c.id.clone(), Doing::runs(c, place)));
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

    /// A status frame that came at `now` says the conversation is in
    /// `state`: `compacting` is a phase from then on (a repeat keeps its
    /// start), and any other state ends that phase. A turn's own phases
    /// follow its events alone.
    fn on_state(&mut self, state: State, now: Instant) {
        if state == State::Compacting {
            self.keep(Doing::Compacting, now);
        } else {
            self.phase.take_if(|p| p.doing == Doing::Compacting);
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
            Some((_, runs)) => self.start(runs.clone(), batch),
            None => self.start(Doing::Working, now),
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
