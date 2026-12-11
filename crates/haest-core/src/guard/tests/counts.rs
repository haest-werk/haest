//! A cap's stop text counts in words that agree with the count: one model
//! call, one repeat, one token.

use super::*;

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
