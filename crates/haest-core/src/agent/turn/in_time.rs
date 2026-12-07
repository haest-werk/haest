//! A step raced against what is left of the turn's time cap. At the cap the
//! step's model call, hooks and tools are cancelled ([`Turn::cut`]) and get
//! [`CUT_GRACE`] to land what they have: the cut call's spend, a tool's own
//! result. The turn then ends capped on time, as it does between steps, and
//! every call still without a result is answered [`CUT`].

use std::{future::Future, pin::pin, time::Duration};

use futures::future::{Either, select};
use tokio_util::sync::CancellationToken;

use super::Turn;
use crate::{
    agent::Agent, caps::TurnCaps, events::TurnOutcome, guard::Deadline, session::split_pending,
};

/// How long a cut step has to land what it has before it is dropped: a
/// workspace gives a killed command about two seconds to drain.
const CUT_GRACE: Duration = Duration::from_secs(5);

/// What a call is answered when the time cap cut its step and its tool gave
/// no result of its own in time.
const CUT: &str = "Cut off: the turn reached its time cap before this tool call finished.";

/// What a step is raced against: the turn's deadline, and the stops it fires.
pub(in crate::agent) struct InTime {
    deadline: Option<Deadline>,
    cut: CancellationToken,
    out_of_time: CancellationToken,
}

impl Turn<'_> {
    /// The race for a step under `caps`: the turn's time cap, if it has one.
    pub(in crate::agent) fn in_time(&self, caps: Option<&TurnCaps>) -> InTime {
        InTime {
            deadline: self.guard.deadline(caps),
            cut: self.cut.clone(),
            out_of_time: self.out_of_time.clone(),
        }
    }

    /// Whether the time cap cut this turn's step, the turn not cancelled
    /// since: it ends on the cap.
    pub(in crate::agent) fn out_of_time(&self) -> bool {
        self.out_of_time.is_cancelled() && !self.cancel.is_cancelled()
    }
}

impl InTime {
    /// `step`'s end, or at the deadline: the turn out of time, its step cut,
    /// and `step`'s end when it lands within [`CUT_GRACE`]; None when it does
    /// not (the step is dropped, a call it ran left without a result).
    pub(in crate::agent) async fn race<F: Future>(self, step: F) -> Option<F::Output> {
        let Some(deadline) = self.deadline else {
            return Some(step.await);
        };
        // The step first: one that ends as the cap is reached ends as usual,
        // and the guard stops the turn before its next step.
        match select(pin!(step), pin!(deadline.reached())).await {
            Either::Left((end, _)) => Some(end),
            Either::Right(((), step)) => {
                // Out of time first: a tool reading its final stop sees it
                // before its cancel fires.
                self.out_of_time.cancel();
                self.cut.cancel();
                tokio::time::timeout(CUT_GRACE, step).await.ok()
            }
        }
    }
}

impl Agent {
    /// How the turn ends when its time cap under `caps` cut its step, the
    /// turn not cancelled meanwhile; else None. Each call of its last answer
    /// still without a result is answered [`CUT`], so the history can be
    /// sent again, and the turn stops on the cap.
    pub(in crate::agent) fn end_if_timed_out(
        &mut self,
        caps: Option<TurnCaps>,
        t: &mut Turn<'_>,
    ) -> Option<TurnOutcome> {
        if !t.out_of_time() {
            return None;
        }
        let open = split_pending(self.history.clone()).pending;
        self.answer_unrun(&open, CUT, t);
        Some(t.guard.time_stop(&caps.unwrap_or_default()).into())
    }
}

#[cfg(test)]
mod tests;
