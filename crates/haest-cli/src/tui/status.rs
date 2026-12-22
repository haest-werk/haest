//! The rows around the composer. Above it, the activity row: what the
//! running turn does and for how long (the spinner's phases), the inputs
//! that wait, the jobs and subagents that run; blank when none does. Under
//! it, as pi has them, two rows: where haest works and on which branch,
//! with the model and its effort at the right, and `sandbox` after them
//! while the edits stay in one; what the turn has spent (the cost line) and
//! how full the context is, with the conversation's spend against its
//! budget at the right (`$2.4345/$20`, colored near the cap) and the key
//! for a new line after it between turns. They follow the stream's frames (here) and are drawn
//! from what they keep ([`draw`]); what does not fit a row is left out,
//! the least needed first.

mod draw;
mod fit;
mod queued;

use std::collections::HashSet;

use haest::{
    LoopEvent, Usage,
    session::{Body, Frame},
    wire::{Outbound, Path},
};

use crate::{
    place::Place,
    render::{SessionSpend, TurnStatus, inert},
};

#[derive(Debug, Clone, Default)]
pub(crate) struct StatusRow {
    /// The renderer's own view of the running turn (the spinner's), as of
    /// the last frame: the row keeps none of its own.
    turn: TurnStatus,
    /// Where haest works; None where the pane was not told.
    place: Option<Place>,
    model: String,
    /// The model's reasoning effort, as the last status said.
    effort: Option<String>,
    /// What the last model call put in the context, and the window it is
    /// measured against, as the last status said.
    context: Option<(u64, u64)>,
    /// The running turn's spend so far (its model calls), or once it ended,
    /// the whole turn's; None before a turn's first model call ends.
    spent: Option<Usage>,
    /// The conversation's spend, as the last status said.
    usd: Option<SessionSpend>,
    /// The conversation's USD cap, as the last status said; None = no cap.
    max_usd: Option<f64>,
    /// The conversation's spend when the running turn started: a status
    /// says it only now and then, the turn's own spend comes with each of
    /// its model calls.
    before: Option<SessionSpend>,
    /// A priced call of the running turn is haest's estimate: it is in the
    /// conversation's USD, which the ledger marks for it. An unpriced one
    /// adds nothing to that USD, and marks nothing.
    priced_estimate: bool,
    /// Inputs that wait for a turn, as the last status said.
    queued: usize,
    /// The first of their texts, as the last status said (made inert as
    /// they are drawn, once cut to their first line).
    waiting: Vec<String>,
    jobs: usize,
    automations: usize,
    /// The subagents running, by their path in the stream.
    agents: HashSet<Path>,
    /// The conversation's edits stay in a sandbox until /apply.
    sandbox: bool,
    /// The running turn was asked to stop: a second Ctrl+C quits.
    stopping: bool,
}

impl StatusRow {
    /// The rows of a pane at `place`.
    pub(crate) fn at(place: Place) -> Self {
        Self {
            place: Some(place),
            ..Self::default()
        }
    }

    /// The conversation's edits stay in a sandbox (`on`), or go to the
    /// disk: true when the rows say something else now.
    pub(crate) fn set_sandbox(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.sandbox, on) != on
    }

    /// The running turn was asked to stop (`asked`), or a new one started:
    /// true when the rows say something else now.
    pub(crate) fn set_stopping(&mut self, asked: bool) -> bool {
        std::mem::replace(&mut self.stopping, asked) != asked
    }

    /// `frame` came, and the renderer, having seen it, says what runs is
    /// `turn` (a turn, or the human's /compact): true when the rows say
    /// something else now.
    pub(crate) fn on(&mut self, frame: &Frame, turn: &TurnStatus) -> bool {
        let main = frame.path.is_main();
        // What runs moves only on the conversation's own frames
        // (`TurnStatus::on_frame`).
        let (starts, moved) = if main {
            let was = self.turn.phase().cloned();
            self.turn.clone_from(turn);
            let now = self.turn.phase();
            (was.is_none() && now.is_some(), was.as_ref() != now)
        } else {
            (false, false)
        };
        let changed = match &frame.body {
            Body::Loop(ev) if main => self.event(ev, starts),
            Body::Wire(Outbound::Status(s)) if main => {
                let model = inert(&s.model_spec).into_owned();
                let effort = s.effort.as_deref().map(|e| inert(e).into_owned());
                let context = s.context.zip(s.window).filter(|(_, w)| *w > 0);
                // A peer's frame: a cap that is no positive amount is none.
                let cap = s.max_usd.filter(|cap| cap.is_finite() && *cap > 0.0);
                let next = (s.queued, SessionSpend::of(s), cap, model, effort, context);
                let was = (
                    self.queued,
                    self.usd,
                    self.max_usd,
                    std::mem::take(&mut self.model),
                    self.effort.take(),
                    self.context,
                );
                let changed = was != next || s.waiting != self.waiting;
                (
                    self.queued,
                    self.usd,
                    self.max_usd,
                    self.model,
                    self.effort,
                    self.context,
                ) = next;
                self.waiting.clone_from(&s.waiting);
                changed
            }
            Body::Wire(Outbound::Jobs { running }) => {
                std::mem::replace(&mut self.jobs, running.len()) != running.len()
            }
            Body::Wire(Outbound::Automations { all }) => {
                std::mem::replace(&mut self.automations, all.len()) != all.len()
            }
            Body::Wire(Outbound::SubagentStarted(_)) => self.agents.insert(frame.path.clone()),
            Body::Wire(Outbound::SubagentStopped { .. }) => self.agents.remove(&frame.path),
            _ => false,
        };
        changed || moved
    }

    /// An event of the conversation's own turn; `starts`, a turn started
    /// with it: true when the rows say something else now, beyond what
    /// runs.
    fn event(&mut self, ev: &LoopEvent, starts: bool) -> bool {
        match ev {
            LoopEvent::Assistant { message } => {
                let u = &message.usage;
                *self.spent.get_or_insert_with(Usage::default) += u;
                self.priced_estimate |= u.estimated && u.cost_usd.is_some();
                true
            }
            LoopEvent::TurnEnd { usage, .. } => {
                self.spent = Some(usage.clone());
                // Until the status after the turn says it.
                self.usd = self.session().or(self.usd);
                // The turn may have switched the branch.
                if let Some(place) = &mut self.place {
                    place.look_again();
                }
                true
            }
            _ => {
                // A turn starts: the last one's spend is no longer what
                // the row is about.
                if starts {
                    self.spent = None;
                    self.before = self.usd;
                    self.priced_estimate = false;
                }
                false
            }
        }
    }

    /// The conversation's spend with the running turn's so far in it,
    /// marked as the ledger marks it: once a priced call is an estimate,
    /// before the turn, in it, or as a status in it says (a subagent's).
    fn session(&self) -> Option<SessionSpend> {
        let turn = self.spent.as_ref().and_then(|u| u.cost_usd);
        let said = self.usd.is_some_and(|s| s.estimated);
        self.before.map(|before| SessionSpend {
            usd: before.usd + turn.unwrap_or(0.0),
            estimated: before.estimated || said || self.priced_estimate,
        })
    }

    /// A turn or the human's /compact runs: the row's clock moves, drawn
    /// again every tick.
    pub(crate) fn ticking(&self) -> bool {
        self.turn.phase().is_some()
    }
}

#[cfg(test)]
mod tests;
