//! How a turn that stopped, or a model call that failed, is told to the
//! human: its error once, a cap's stop text as it is, a remedy where the
//! kind of failure has one.

use haest::{ErrorKind, core::remedy::Limit};

use super::*;

/// A failed turn says why, once: a failed model call through its message,
/// anything else (a hook's refusal, a turn that could not start) at its end.
#[test]
fn a_failed_turn_shows_its_error_once() {
    let (_, err) = render(false, &[turn_end(StopReason::Error, Some("over budget"))]);
    assert!(err.contains("over budget"), "{err}");

    let mut failed = AssistantMessage::start("p", "m");
    failed.stop_reason = StopReason::Error;
    failed.error_message = Some("503 from the provider".into());
    let evs = [
        LoopEvent::Assistant { message: failed },
        turn_end(StopReason::Error, Some("503 from the provider")),
    ];
    let (_, err) = render(false, &evs);
    assert_eq!(err.matches("503 from the provider").count(), 1, "{err}");
}

/// The stop text of a turn end [`capped`] makes.
const STOP: &str = "Turn stopped: capped.";

/// A turn end the cap `limit` stopped, its stop text [`STOP`].
fn capped(limit: Limit) -> LoopEvent {
    let end = haest::TurnOutcome::error(StopReason::MaxTokens, STOP).with_limit(limit);
    LoopEvent::turn_end(end, Usage::default(), 1)
}

/// A turn a cap stopped shows its stop text as it is, as haest-acp and
/// haest-gui do: haest's text already says the turn stopped and why, so
/// nothing is wrapped around it. A failed turn's error still says it failed.
#[test]
fn a_stop_text_is_shown_as_it_is() {
    let (_, err) = render(false, &[capped(Limit::TurnSteps(3))]);
    assert!(err.lines().any(|l| l == STOP), "{err}");

    let failed = "503 from the provider";
    let (_, err) = render(false, &[turn_end(StopReason::Error, Some(failed))]);
    assert!(
        err.lines().any(|l| l.contains(failed) && l != failed),
        "{err}"
    );
}

/// An interrupted turn shows no text its end carries (a provider's echo of
/// the cut), as haest-acp shows none: the human knows they stopped it.
#[test]
fn an_interrupted_turn_shows_no_stop_text() {
    let echo = "the stream was closed";
    let (_, err) = render(false, &[turn_end(StopReason::Aborted, Some(echo))]);
    assert!(!err.contains(echo), "{err}");
}

/// A turn a turn cap stopped tells the human how to go on (the agent's own
/// stop text does not: a subagent's is its parent's result); another stop
/// does not.
#[test]
fn a_turn_a_turn_cap_stopped_says_a_message_goes_on() {
    let stopped = |limit| render(false, &[capped(limit)]).1;
    let hint = "Post a message to continue; the turn caps reset each turn.";
    assert!(stopped(Limit::TurnSteps(3)).contains(hint));
    assert!(!stopped(Limit::RequestTokens(9)).contains(hint));
}

/// A failed model call says what to do about it when its kind says: a spent
/// key limit is said to be one, not a rate limit.
#[test]
fn a_failed_call_of_a_known_kind_says_what_to_do() {
    let failed = |kind| {
        let mut m = AssistantMessage::start("p", "m");
        m.stop_reason = StopReason::Error;
        m.error_message = Some("402 spent".into());
        m.error_kind = kind;
        let (_, err) = render(false, &[LoopEvent::Assistant { message: m }]);
        err
    };
    let spent = failed(Some(ErrorKind::PaymentRequired));
    assert!(spent.contains("402 spent"), "{spent}");
    assert!(spent.contains("No credit to spend"), "{spent}");
    assert!(spent.contains("credit"), "{spent}");
    let unknown = failed(None);
    assert!(
        unknown.contains("402 spent") && !unknown.contains("credit"),
        "{unknown}"
    );
}
