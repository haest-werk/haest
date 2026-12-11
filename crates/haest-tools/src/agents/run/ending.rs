//! How a subagent's turn ended ([`Ending`]), what its caller reads of it,
//! and what stopped it from outside.

use haest_core::{StopReason, TurnOutcome};
use tokio_util::sync::CancellationToken;

use super::{super::Ending, Run};

/// How the turn ended, from how its loop said it ended (`end`) and what
/// stopped it from outside (`aborted`). A turn that answered after its
/// wind-down notice concluded because it was told to: it is capped, its
/// work maybe unfinished.
pub(super) fn ending(end: &TurnOutcome, aborted: Option<Ending>) -> Ending {
    if end.stop_reason == StopReason::EndTurn && end.error.is_none() {
        return end.wound_down.map_or(Ending::Answered, |meter| {
            Ending::capped(format!("it wound down ({meter})"), None)
        });
    }
    if let Some(aborted) = aborted {
        return aborted;
    }
    let why = (end.error.clone()).unwrap_or_else(|| end.stop_reason.as_str().into());
    match end.stop_reason {
        StopReason::MaxTokens => Ending::capped(why, end.limit),
        _ => Ending::failed(why, end.error_kind),
    }
}

/// The answer as the caller reads it: the last text, and why the turn
/// stopped early when it did (with the failure's sort, when one is named).
pub(super) fn answer(text: &str, end: &TurnOutcome, ending: &Ending) -> String {
    let text = if text.is_empty() { "(no answer)" } else { text };
    let why = match ending {
        Ending::Answered => return text.to_string(),
        Ending::Capped { why, .. } => why.clone(),
        Ending::Failed { why, kind } => {
            kind.map_or_else(|| why.clone(), |kind| format!("{why} ({kind})"))
        }
        _ => (end.error.clone()).unwrap_or_else(|| end.stop_reason.as_str().into()),
    };
    format!("{text}\n\n[the agent stopped early: {why}]")
}

pub(super) async fn cancelled(t: Option<&CancellationToken>) {
    match t {
        Some(t) => t.cancelled().await,
        None => std::future::pending().await,
    }
}

/// Its caller's stop is final: nothing goes on with its call.
pub(super) fn stopped_for_good(run: &Run) -> bool {
    (run.for_good.as_ref()).is_some_and(CancellationToken::is_cancelled)
}

/// What stopped a member from outside, if anything did. A suspend outside
/// a durable run (`durable`) is a stop: there is no run to go on with, and
/// so is a caller's stop that is final (`run.for_good`).
pub(super) fn aborted(
    run: &Run,
    caller: Option<&CancellationToken>,
    durable: bool,
) -> Option<Ending> {
    if run.stop.is_cancelled() || stopped_for_good(run) {
        Some(Ending::Stopped)
    } else if run.suspend.is_cancelled() {
        Some(if durable {
            Ending::Suspended
        } else {
            Ending::Stopped
        })
    } else if caller.is_some_and(CancellationToken::is_cancelled) {
        Some(Ending::CallerCancelled)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use haest_core::{
        messages::ErrorKind,
        remedy::Limit,
        threshold::{Meter, Scope},
    };

    use super::*;

    /// A subagent whose model call failed tells its parent what sort of
    /// failure it was (a spent key is not worth a retry); one stopped by a
    /// cap names the cap; one that wound down is stopped early too, naming
    /// the meter it wound down on; one that answered is answered.
    #[test]
    fn a_stopped_early_subagent_says_why_and_an_answered_one_does_not() {
        let mut failed = TurnOutcome::error(StopReason::Error, "no credit");
        failed.error_kind = Some(ErrorKind::PaymentRequired);
        let got = ending(&failed, None);
        let kind = Some(ErrorKind::PaymentRequired);
        assert!(
            matches!(&got, Ending::Failed { kind: k, .. } if *k == kind),
            "{got:?}"
        );
        let text = answer("partial", &failed, &got);
        assert!(text.contains(ErrorKind::PaymentRequired.as_str()), "{text}");

        let steps = Limit::SubagentSteps(3);
        let capped = TurnOutcome::error(StopReason::MaxTokens, "3 model calls").with_limit(steps);
        let got = ending(&capped, None);
        assert!(matches!(&got, Ending::Capped { limit, .. } if *limit == Some(steps)));

        let meter = Meter::Usd(Scope::Turn);
        let mut wound = TurnOutcome::new(StopReason::EndTurn);
        wound.wound_down = Some(meter);
        let got = ending(&wound, None);
        assert!(got.stopped_early(), "{got:?}");
        let text = answer("summary", &wound, &got);
        assert!(text.contains(&meter.to_string()), "{text}");

        let answered = TurnOutcome::new(StopReason::EndTurn);
        assert_eq!(ending(&answered, None), Ending::Answered);
        assert_eq!(answer("done", &answered, &Ending::Answered), "done");
    }
}
