//! Taking back steering the model never read ([`AgentControl::withdraw`]),
//! by its receipt; the human's stop between turns ([`AgentControl::abort`]);
//! and a busy period's stop ([`AgentControl::busy`]).

use super::*;
use crate::{
    agent::test_support::*,
    events::LoopEvent,
    messages::{Message, StopReason},
    testing::{ScriptedProvider, text_answer, tool_answer},
};

/// Steering still queued comes back out by its receipt, one entry at a
/// time, the others left as they were; once it is out, it is not there to
/// take again.
#[test]
fn withdraw_takes_back_one_unread_steer() {
    let control = AgentControl::new();
    let first = control.steer("first");
    let second = control.steer("second");
    assert!(control.withdraw(first));
    assert!(!control.withdraw(first), "taken already");
    assert!(control.is_queued(second));
    assert_eq!(control.take_queued().as_deref(), Some("second"));
    assert!(!control.is_queued(second), "a host took it");
    assert!(!control.withdraw(second), "a host took it");
}

/// T57 B1: two inputs with the same text (a person's and another
/// program's) are two entries: withdrawing one by its receipt leaves the
/// other, whichever was steered first.
#[test]
fn equal_texts_are_told_apart_by_their_receipts() {
    for persons_first in [true, false] {
        let control = AgentControl::new();
        let (persons, theirs) = if persons_first {
            let p = control.steer("yes");
            (p, control.steer("yes"))
        } else {
            let t = control.steer("yes");
            (control.steer("yes"), t)
        };
        assert!(control.withdraw(persons), "persons_first: {persons_first}");
        assert!(control.is_queued(theirs), "persons_first: {persons_first}");
        assert!(
            !control.is_queued(persons),
            "persons_first: {persons_first}"
        );
        assert_eq!(control.queued(), 1);
    }
}

/// Steering the loop took to land and dropped before it did (the time cap
/// cut the step) goes back as the entries it was, each under its own
/// receipt, there to take back on its own.
#[test]
fn steering_dropped_before_it_landed_keeps_its_receipts() {
    let control = AgentControl::new();
    let arrival = control.steer("an arrival");
    let persons = control.steer("the human's");
    let unread = control.take_unread().expect("two steered");
    assert_eq!(unread.text(), "an arrival\n\nthe human's");
    assert!(!control.is_queued(persons), "out while it lands");
    drop(unread);
    assert!(control.withdraw(persons));
    assert!(control.is_queued(arrival));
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
    let mut steered = None;
    let mut sink = |ev: LoopEvent| {
        if matches!(ev, LoopEvent::Assistant { .. }) && steered.is_none() {
            steered = Some(control.steer("read it"));
        }
    };
    let _ = agent.run("go", &mut sink).await;
    let steered = steered.expect("steered at the first answer");
    assert!(!agent.control().is_queued(steered));
    assert!(!agent.control().withdraw(steered));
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
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
    assert!(!control.interrupted(), "the turn that began cleared it");
}

/// T57 B4: inside a busy period, a stop between two turns (a resumed turn
/// ended, the input the human typed has not begun) stops the next one: it
/// begins stopped, ends aborted with its input unread and nothing in
/// history, and the stop holds until the period ends. Without the stop the
/// second turn runs.
#[tokio::test]
async fn a_stop_between_a_busy_periods_turns_stops_the_next_one() {
    for stops in [true, false] {
        let p = ScriptedProvider::new([text_answer("first"), text_answer("second")]);
        let (mut agent, _) = agent_with(&p, Opts::default());
        let control = agent.control();
        let busy = control.busy();
        let first = agent.run("resumed", &mut Vec::<LoopEvent>::new()).await;
        assert_eq!(first.stop_reason, StopReason::EndTurn);
        if stops {
            control.abort();
        }
        let second = agent.run("typed", &mut Vec::<LoopEvent>::new()).await;
        let typed_read =
            (agent.history().iter()).any(|m| matches!(m, Message::User(u) if u.content == "typed"));
        assert_eq!(typed_read, !stops, "stops: {stops}");
        assert_eq!(second.input_unread, stops, "stops: {stops}");
        let end = if stops {
            StopReason::Aborted
        } else {
            StopReason::EndTurn
        };
        assert_eq!(second.stop_reason, end, "stops: {stops}");
        assert_eq!(control.interrupted(), stops, "it holds in the period");
        drop(busy);
        let _next = control.busy();
        assert!(!control.interrupted(), "a new period clears it");
    }
}

/// A period opened inside another is part of it: opening it clears no
/// stop the outer one holds.
#[test]
fn a_period_inside_another_keeps_its_stop() {
    let control = AgentControl::new();
    let outer = control.busy();
    control.abort();
    let inner = control.busy();
    assert!(control.interrupted());
    drop(inner);
    assert!(control.interrupted(), "the outer period still holds it");
    drop(outer);
}
