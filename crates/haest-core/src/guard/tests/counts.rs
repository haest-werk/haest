//! A cap's stop text, and its nudge at half the cap, count in words that
//! agree with the count: one model call, one repeat, one token.

use super::{repeats::same, *};

/// The turn's error for the cap `set` puts on a guard that `run` brought
/// to it, `usage` spent.
fn stop_text(
    set: impl FnOnce(&mut TurnCaps),
    run: impl FnOnce(&mut TurnGuard),
    usage: &Usage,
) -> String {
    let mut guard = TurnGuard::new(Arc::new(TestHooks::default()), None, Remedies::default());
    run(&mut guard);
    let caps = turn_caps(set);
    let stop = guard.stop(usage, Some(&caps)).expect("at the cap");
    TurnOutcome::from(stop).error.expect("a stop text")
}

#[test]
fn a_cap_of_one_counts_one_in_the_singular() {
    let none = Usage::default();
    let steps = stop_text(|l| l.max_turn_steps = 1, |g| g.steps = 1, &none);
    assert_eq!(steps, "Turn stopped: it made 1 model call, the cap is 1.");

    let call = crate::messages::ToolCall {
        id: "a".into(),
        name: "Echo".into(),
        input: Default::default(),
    };
    let once = |g: &mut TurnGuard| g.answered(&call, &ToolOutput::text("x"));
    let repeats = stop_text(|l| l.max_repeats = 1, once, &none);
    assert_eq!(
        repeats,
        "Turn stopped: Echo was called 1 time with identical input and returned the identical result each time -- haest was stuck in a loop (the cap is 1 repeat)."
    );

    let one = Usage {
        input: 1,
        ..Usage::default()
    };
    let tokens = stop_text(|l| l.max_turn_tokens = 1, |_| {}, &one);
    assert_eq!(tokens, "Turn stopped: it billed 1 token, the cap is 1.");
}

/// The nudge for the cap `set` puts on a guard that `run` brought to half
/// of it, `usage` spent.
fn nudge_text(
    set: impl FnOnce(&mut TurnCaps),
    run: impl FnOnce(&mut TurnGuard),
    usage: &Usage,
) -> String {
    let mut guard = TurnGuard::new(Arc::new(TestHooks::default()), None, Remedies::default());
    run(&mut guard);
    guard
        .nudge(usage, Some(&turn_caps(set)))
        .expect("at half the cap")
}

/// The nudge at half a cap of two model calls comes after one: a turn run
/// under `max_turn_steps = 2` is told "1 model call", not "1 model calls".
#[tokio::test]
async fn half_a_cap_of_two_model_calls_nudges_at_one_model_call() {
    let p = ScriptedProvider::new(same(3));
    let (mut agent, _) = agent_with(&p, capped(|l| l.max_turn_steps = 2));
    let events = collect(&mut agent, "go").await;
    let nudge = events.iter().find_map(|e| match e {
        LoopEvent::Guard { text } => Some(text),
        _ => None,
    });
    let nudge = nudge.expect("a nudge at half the cap");
    assert!(nudge.contains("You have made 1 model call this"), "{nudge}");
}

/// The token nudge and the repeat nudge count one in the singular too: one
/// token at half a cap of two, and a repeat cap of one, which two identical
/// calls in one step reach before the guard stops the turn.
#[test]
fn a_nudge_counts_one_in_the_singular() {
    let one = Usage {
        input: 1,
        ..Usage::default()
    };
    let tokens = nudge_text(|l| l.max_turn_tokens = 2, |_| {}, &one);
    assert!(tokens.contains("billed 1 token;"), "{tokens}");

    let call = crate::messages::ToolCall {
        id: "a".into(),
        name: "Echo".into(),
        input: Default::default(),
    };
    let twice = |g: &mut TurnGuard| {
        g.answered(&call, &ToolOutput::text("x"));
        g.answered(&call, &ToolOutput::text("x"));
    };
    let repeats = nudge_text(|l| l.max_repeats = 1, twice, &Usage::default());
    assert!(repeats.contains("At 1 repeat the turn"), "{repeats}");
}
