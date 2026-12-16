//! Taking back steering the model never read ([`AgentControl::withdraw`]),
//! by its receipt; the human's stop between turns ([`AgentControl::abort`]);
//! and a busy period's stop ([`AgentControl::busy`]).

use super::*;
use crate::{
    agent::test_support::*,
    agent::{InputPart, TurnInput},
    events::LoopEvent,
    messages::{Message, StopReason},
    testing::{ScriptedProvider, text_answer, tool_answer},
};

/// The new public `Busy` and `SteerId` cross threads and `catch_unwind`
/// (RS-PUB-6, RS-TEST-4): a field that drops one fails this build, before
/// a release gives cargo-semver-checks a baseline to compare with.
#[test]
fn busy_and_steer_ids_cross_threads_and_unwinding() {
    fn shareable<T: Send + Sync + Unpin + std::panic::UnwindSafe + std::panic::RefUnwindSafe>() {}
    shareable::<Busy>();
    shareable::<SteerId>();
    shareable::<AgentControl>();
    shareable::<TurnInput>();
    shareable::<InputPart>();
}

/// Steering still queued comes back out by its receipt, one entry at a
/// time, the others left as they were; once it is out, it is not there to
/// take again.
#[test]
fn withdraw_takes_back_one_unread_steer() {
    let control = AgentControl::new();
    let first = control.steer("first");
    let second = control.steer("second");
    assert_eq!(control.withdraw(first), Some("first".into()));
    assert_eq!(control.withdraw(first), None, "taken already");
    assert!(control.is_queued(second));
    assert_eq!(control.take_queued(), Some("second".into()));
    assert!(!control.is_queued(second), "a host took it");
    assert_eq!(control.withdraw(second), None, "a host took it");
}

/// The queued texts, oldest first, duplicates apart: what a host lists
/// as waiting (T3). Taking them out (a withdraw, `take_queued`) drops
/// them from the list; nothing appears twice for one entry.
#[test]
fn queued_texts_are_the_queued_inputs_oldest_first() {
    let control = AgentControl::new();
    assert!(control.queued_texts().is_empty());
    let first = control.steer("first");
    control.steer("again");
    control.steer("again");
    assert_eq!(control.queued_texts(), ["first", "again", "again"]);
    assert_eq!(control.withdraw(first), Some("first".into()));
    assert_eq!(control.queued_texts(), ["again", "again"]);
    let both = TurnInput::new().with_message("again").with_message("again");
    assert_eq!(control.take_queued(), Some(both), "each its own part");
    assert!(control.queued_texts().is_empty());
}

/// T177: haest's own note steered in stays a note, beside a sender's
/// message: taken as the next turn's input, each is its own part, of its
/// own kind; withdrawn, a note comes back as one. A note is no input
/// anyone waits on: never counted or listed as queued.
#[test]
fn a_steered_note_stays_a_note() {
    let control = AgentControl::new();
    control.steer(InputPart::Note("haest's own".into()));
    let theirs = control.steer("a job ended");
    let note = control.steer(InputPart::Note("another".into()));
    assert_eq!(control.queued(), 1);
    assert_eq!(control.queued_texts(), ["a job ended"]);
    assert_eq!(
        control.withdraw(note),
        Some(InputPart::Note("another".into()))
    );
    assert!(control.is_queued(theirs));
    let next = TurnInput::new()
        .with_note("haest's own")
        .with_message("a job ended");
    assert_eq!(control.take_queued(), Some(next));
}

/// T57 round 2 N1: receipts are unique in the process, so one control's
/// receipt never takes back another control's input.
#[test]
fn a_receipt_names_its_own_controls_input_only() {
    let (one, two) = (AgentControl::new(), AgentControl::new());
    let ones = one.steer("one's");
    let twos = two.steer("two's");
    assert_ne!(ones, twos);
    assert_eq!(two.withdraw(ones), None, "not two's input");
    assert!(!two.is_queued(ones));
    assert_eq!(two.withdraw(twos), Some("two's".into()));
    assert_eq!(one.withdraw(ones), Some("one's".into()));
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
        assert_eq!(
            control.withdraw(persons),
            Some("yes".into()),
            "persons_first: {persons_first}"
        );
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
/// receipt, there to take back on its own, in front of what was steered
/// while it was out.
#[test]
fn steering_dropped_before_it_landed_keeps_its_receipts() {
    let control = AgentControl::new();
    let arrival = control.steer("an arrival");
    let persons = control.steer("the human's");
    let unread = control.take_unread().expect("two steered");
    let parts: Vec<&str> = unread.parts().map(InputPart::text).collect();
    assert_eq!(parts, ["an arrival", "the human's"]);
    assert!(!control.is_queued(persons), "out while it lands");
    let later = control.steer("later");
    drop(unread);
    assert_eq!(control.withdraw(persons), Some("the human's".into()));
    assert!(control.is_queued(arrival));
    assert!(control.is_queued(later));
    assert_eq!(
        control.take_queued(),
        Some(
            TurnInput::new()
                .with_message("an arrival")
                .with_message("later")
        ),
        "what went back comes first"
    );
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
    assert_eq!(agent.control().withdraw(steered), None);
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
