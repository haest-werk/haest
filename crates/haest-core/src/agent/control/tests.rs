//! Taking back steering the model never read ([`AgentControl::withdraw`]),
//! and the human's stop between turns ([`AgentControl::abort`]).

use super::*;
use crate::{
    agent::test_support::*,
    events::LoopEvent,
    testing::{ScriptedProvider, text_answer, tool_answer},
};

/// Steering still queued comes back out, one entry at a time, the others
/// left as they were; once it is out, it is not there to take again.
#[test]
fn withdraw_takes_back_one_unread_steer() {
    let control = AgentControl::new();
    control.steer("first");
    control.steer("second");
    assert!(control.withdraw("first"));
    assert!(!control.withdraw("first"), "taken already");
    assert!(!control.withdraw("third"), "never steered");
    assert_eq!(control.take_queued().as_deref(), Some("second"));
}

/// Steering the loop took to land and dropped before it did (the time cap
/// cut the step) goes back as the entries it was, each one there to take
/// back on its own.
#[test]
fn steering_dropped_before_it_landed_can_be_withdrawn() {
    let control = AgentControl::new();
    control.steer("an arrival");
    control.steer("the human's");
    let unread = control.take_unread().expect("two steered");
    assert_eq!(unread.text(), "an arrival\n\nthe human's");
    drop(unread);
    assert!(control.withdraw("the human's"));
    assert_eq!(control.take_queued().as_deref(), Some("an arrival"));
}

/// Steering that landed in a turn is in history: the model read it, so it
/// is not there to take back.
#[tokio::test]
async fn steering_that_landed_is_not_withdrawn() {
    let p = ScriptedProvider::new([
        tool_answer(&[("a", "Echo", serde_json::json!({"v": "1"}))]),
        text_answer("x"),
    ]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    let control = agent.control();
    let mut steered = false;
    let mut sink = |ev: LoopEvent| {
        if matches!(ev, LoopEvent::Assistant { .. }) && !steered {
            control.steer("read it");
            steered = true;
        }
    };
    let _ = agent.run("go", &mut sink).await;
    assert!(!agent.control().withdraw("read it"));
}

/// The human's stop between turns stops nothing, and says it came until
/// the next turn begins.
#[tokio::test]
async fn a_stop_between_turns_holds_until_the_next_turn_begins() {
    let p = ScriptedProvider::new([text_answer("one")]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    let control = agent.control();
    control.abort();
    assert!(control.interrupted(), "the stop came");
    let end = agent.run("go", &mut Vec::<LoopEvent>::new()).await;
    assert_eq!(end.stop_reason, crate::StopReason::EndTurn, "{end:?}");
    assert!(!control.interrupted(), "the turn that began cleared it");
}
