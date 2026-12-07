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
    agent::Agent,
    caps::TurnCaps,
    events::TurnOutcome,
    guard::Deadline,
    messages::StopReason,
    session::{INTERRUPTED, pending_calls},
};

/// How long a cut step has to land what it has before it is dropped: a
/// workspace gives a killed command about two seconds to drain.
const CUT_GRACE: Duration = Duration::from_secs(5);

/// What a call is answered when the time cap cut its step and its tool gave
/// no result of its own in time.
const CUT: &str = "Cut off: the turn reached its time cap before this tool call finished.";

/// Whether the time cap cut the step (`out_of_time`), the turn not stopped
/// since (`cancel`): the turn ends on the cap, and the calls it did not run
/// are answered [`CUT`]. A turn stopped inside the grace ends as stopped.
pub(in crate::agent) fn timed_out(
    out_of_time: &CancellationToken,
    cancel: &CancellationToken,
) -> bool {
    out_of_time.is_cancelled() && !cancel.is_cancelled()
}

/// What a step is raced against: the turn's deadline under its caps, and
/// the stops it fires.
pub(in crate::agent) struct InTime {
    deadline: Option<(Deadline, TurnCaps)>,
    cut: CancellationToken,
    out_of_time: CancellationToken,
}

/// How a raced step ended.
pub(in crate::agent) enum Raced<T> {
    /// Before the deadline.
    Ended(T),
    /// The deadline cut it under `caps`: its end when it landed within
    /// [`CUT_GRACE`], None when it was dropped.
    Cut { end: Option<T>, caps: TurnCaps },
}

impl Turn<'_> {
    /// The race for a step under `caps`: the turn's time cap, if it has one.
    pub(in crate::agent) fn in_time(&self, caps: Option<TurnCaps>) -> InTime {
        InTime {
            deadline: caps.and_then(|c| Some((self.guard.deadline(&c)?, c))),
            cut: self.cut.clone(),
            out_of_time: self.out_of_time.clone(),
        }
    }

    /// [`timed_out`], for this turn.
    pub(in crate::agent) fn out_of_time(&self) -> bool {
        timed_out(&self.out_of_time, &self.cancel)
    }
}

impl InTime {
    /// `step` raced against the deadline. At the deadline, or before the
    /// first poll when it has passed (a resume's), the turn is out of time,
    /// its step cut and given [`CUT_GRACE`].
    pub(in crate::agent) async fn race<F: Future>(self, step: F) -> Raced<F::Output> {
        let Some((deadline, caps)) = self.deadline else {
            return Raced::Ended(step.await);
        };
        let mut step = pin!(step);
        // The step first: one that ends as the cap is reached ends as usual,
        // and the guard stops the turn before its next step.
        if !deadline.passed()
            && let Either::Left((end, _)) = select(step.as_mut(), pin!(deadline.reached())).await
        {
            return Raced::Ended(end);
        }
        // Out of time first: a tool reading its final stop sees it before
        // its cancel fires.
        self.out_of_time.cancel();
        self.cut.cancel();
        let end = tokio::time::timeout(CUT_GRACE, step).await.ok();
        Raced::Cut { end, caps }
    }
}

impl Agent {
    /// How the turn ends after a raced step, or None to go on.
    ///
    /// Cut with the turn out of time, each call of its last answer still
    /// without a result is answered [`CUT`], so the history can be sent
    /// again, and the turn stops on the cap. Cut and stopped inside the
    /// grace, it ends as stopped: on the step's own end, or Aborted when
    /// the step was dropped.
    ///
    /// Whichever way the step ended, each call the history still has open
    /// is answered [`INTERRUPTED`] then, unless the turn waits on it, or a
    /// suspended durable run leaves it to its resume. A stop can land
    /// between the reads of the turn's stops that a step makes, so the
    /// history says which calls are open, not those reads.
    pub(in crate::agent) fn after_race(
        &mut self,
        raced: Raced<Option<TurnOutcome>>,
        t: &mut Turn<'_>,
    ) -> Option<TurnOutcome> {
        let end = match raced {
            Raced::Ended(end) => end,
            Raced::Cut { caps, .. } if t.out_of_time() => {
                let open = pending_calls(&self.history);
                self.answer_unrun(&open, CUT, t);
                return Some(t.guard.time_stop(&caps).into());
            }
            Raced::Cut { end, .. } => Some(
                end.flatten()
                    .unwrap_or_else(|| TurnOutcome::new(StopReason::Aborted)),
            ),
        };
        let open = pending_calls(&self.history);
        let waits = matches!(&end, Some(e) if e.stop_reason == StopReason::Waiting);
        if !open.is_empty() && !waits {
            self.answer_unrun_unless_left(&open, INTERRUPTED, t);
        }
        end
    }
}

#[cfg(test)]
mod tests;
