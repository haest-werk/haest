//! The session's spend under the composer is marked approximate once some
//! of it is haest's estimate of a call cut before its provider counted it.

use super::*;

/// A model call of the running turn that cost `usd` (None: the model has
/// no price), `estimated` or not.
fn call(seq: u64, usd: Option<f64>, estimated: bool) -> Frame {
    let mut message = AssistantMessage::start("p", "m");
    message.usage.input = 1200;
    message.usage.cost_usd = usd;
    message.usage.estimated = estimated;
    loop_frame(seq, LoopEvent::Assistant { message })
}

/// A turn starts.
fn start(seq: u64) -> Frame {
    let ev = LoopEvent::ToolCallStart {
        id: "c1".into(),
        name: "Bash".into(),
    };
    loop_frame(seq, ev)
}

/// A turn that spent `usage` ends.
fn end(seq: u64, usage: Usage) -> Frame {
    let end = LoopEvent::TurnEnd {
        stop_reason: StopReason::EndTurn,
        usage,
        duration_ms: 1,
        error: None,
        limit: None,
    };
    loop_frame(seq, end)
}

/// The figures on the spend row marked approximate beyond the turn's own
/// (its tokens and cost): 1 when the session's spend is.
fn session_marks(fed: &Fed) -> usize {
    let marks = |s: &str| s.matches('≈').count();
    let row = text(&fed.row.footer(200)[1]);
    let turn = (fed.row.spent.as_ref()).map_or(0, |u| marks(&cost_line(u, None)));
    marks(&row) - turn
}

/// While a turn runs, an estimated call in it marks the session's spend at
/// once, before any status says so; the status after it keeps the mark,
/// and so does a later turn whose calls were all counted.
#[test]
fn an_estimated_call_marks_the_sessions_spend_from_then_on() {
    let now = Instant::now();
    let mut fed = Fed::default();
    fed.on(&wire_frame(1, spent(State::Idle, 0.01, false)), now);
    fed.on(&start(2), now);
    fed.on(&call(3, Some(0.0005), false), now);
    assert_eq!(session_marks(&fed), 0, "every call counted");

    fed.on(&call(4, Some(0.0005), true), now);
    assert_eq!(session_marks(&fed), 1, "the running turn's call was cut");
    fed.on(&wire_frame(5, spent(State::Running, 0.011, true)), now);
    assert_eq!(session_marks(&fed), 1, "the status says it too");

    let usage = Usage::default().with_cost_usd(0.001).with_estimated(true);
    fed.on(&end(6, usage), now);
    assert_eq!(session_marks(&fed), 1, "the turn ended");
    fed.on(&wire_frame(7, spent(State::Idle, 0.011, true)), now);
    fed.on(&start(8), now);
    fed.on(&call(9, Some(0.0005), false), now);
    assert_eq!(session_marks(&fed), 1, "a later counted turn");
}

/// An estimated call with no price adds nothing to the session's USD, so
/// it never marks it: not while the turn runs, nor when it ends, nor when
/// the status after it comes. The ledger says the same.
#[test]
fn an_unpriced_estimated_call_leaves_the_sessions_spend_unmarked() {
    let now = Instant::now();
    let mut fed = Fed::default();
    fed.on(&wire_frame(1, spent(State::Idle, 0.01, false)), now);
    fed.on(&start(2), now);
    fed.on(&call(3, Some(0.0005), false), now);
    fed.on(&call(4, None, true), now);
    assert_eq!(session_marks(&fed), 0, "the cut call had no price");

    let usage = Usage::default()
        .with_input(2400)
        .with_cost_usd(0.0005)
        .with_estimated(true);
    fed.on(&end(5, usage), now);
    assert_eq!(session_marks(&fed), 0, "the turn ended");
    fed.on(&wire_frame(6, spent(State::Idle, 0.0105, false)), now);
    assert_eq!(session_marks(&fed), 0, "the status after it");
}

/// A status that comes while the turn runs (a subagent's estimated call in
/// the conversation's ledger) marks the session's spend at once.
#[test]
fn a_running_status_that_says_estimated_marks_the_sessions_spend() {
    let now = Instant::now();
    let mut fed = Fed::default();
    fed.on(&wire_frame(1, spent(State::Idle, 0.01, false)), now);
    fed.on(&start(2), now);
    fed.on(&call(3, Some(0.0005), false), now);
    fed.on(&wire_frame(4, spent(State::Running, 0.02, true)), now);
    assert_eq!(session_marks(&fed), 1, "the ledger holds an estimate");
}
