//! The hub on a clock the test moves: when a loop runs, how its life ends,
//! and the one check at a self-paced loop's turn end.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use haest_core::{
    Agent, AgentControl, AgentDeps, AgentOptions, SharedDeps, ShutWorkspace, Tools,
    testing::ScriptedProvider,
};

use super::*;
use crate::{InboxQueue, testkit};

const MIN: u64 = 60_000;
const T0: u64 = 1_800_000_000_000;

/// A hub at [`T0`] on a clock the test sets, and the inbox it fires into.
fn hub() -> (LoopHub, Arc<AtomicU64>, InboxQueue) {
    let (hooks, _) = testkit::hooks(testkit::settings());
    let (sender, queue) = crate::inbox::inbox(&hooks, 0);
    let now = Arc::new(AtomicU64::new(T0));
    let clock = now.clone();
    let hub = LoopHub::new((move || clock.load(Ordering::Relaxed)).into(), sender);
    (hub, now, queue)
}

/// The control of an agent that never runs, for [`InboxQueue::take`].
fn control() -> AgentControl {
    let shared = SharedDeps::new(ScriptedProvider::new([]).resolver(), "/w", ShutWorkspace);
    Agent::new(
        AgentDeps::new(shared, Tools::new(), ""),
        AgentOptions::new("scripted:m"),
    )
    .control()
}

/// How many runs wait in the inbox, taken.
fn runs(queue: &mut InboxQueue) -> usize {
    queue
        .take(&control())
        .map_or(0, |input| input.parts().len())
}

#[tokio::test]
async fn a_fixed_loop_runs_on_its_slots_and_makes_none_up() {
    let (hub, now, mut queue) = hub();
    let (task, _) = hub.start("check", Pace::Every(5 * MIN)).unwrap();
    assert_eq!(task.runs, 1, "the first run is the caller's, now");
    assert!(hub.armed());
    assert_eq!(hub.next_due_in(), Some(5 * MIN));

    hub.fire_due(false);
    assert_eq!(runs(&mut queue), 0, "nothing due yet");

    now.store(T0 + 5 * MIN, Ordering::Relaxed);
    hub.fire_due(false);
    assert_eq!(runs(&mut queue), 1);

    // A long turn held the session past three slots: one run, then the next slot.
    now.store(T0 + 27 * MIN, Ordering::Relaxed);
    hub.fire_due(false);
    assert_eq!(runs(&mut queue), 1);
    assert_eq!(hub.next_due_in(), Some(3 * MIN));
    assert_eq!(hub.list()[0].runs, 3);
}

#[tokio::test]
async fn while_the_gate_holds_a_fixed_loops_runs_are_skipped() {
    let (hub, now, mut queue) = hub();
    hub.start("check", Pace::Every(MIN)).unwrap();
    now.store(T0 + MIN, Ordering::Relaxed);
    hub.fire_due(true);
    assert_eq!(runs(&mut queue), 0);
    assert_eq!(hub.list()[0].runs, 1, "a skipped run is not counted");
    assert_eq!(hub.next_due_in(), Some(MIN), "the next slot is still kept");
}

#[tokio::test]
async fn a_loop_runs_once_more_after_seven_days_and_ends() {
    let (hub, now, mut queue) = hub();
    hub.start("check", Pace::Every(60 * MIN)).unwrap();
    now.store(T0 + LOOP_LIFE_MS, Ordering::Relaxed);
    hub.fire_due(false);
    assert_eq!(runs(&mut queue), 1, "the last run");
    assert!(hub.list().is_empty());
    assert!(!hub.armed());

    // A self-paced one too, at its first wakeup past its life.
    hub.start("watch", Pace::SelfPaced).unwrap();
    hub.wake_in(60_000, None).unwrap();
    now.store(T0 + 2 * LOOP_LIFE_MS, Ordering::Relaxed);
    hub.fire_due(false);
    assert_eq!(runs(&mut queue), 1);
    assert!(hub.list().is_empty());
}

#[tokio::test]
async fn an_unscheduled_self_paced_loop_is_reminded_once_then_ended() {
    let (hub, _, _queue) = hub();
    let (task, _) = hub.start("until green", Pace::SelfPaced).unwrap();
    assert!(!hub.armed(), "nothing scheduled yet");
    assert!(matches!(hub.at_turn_end(), TurnEnd::Remind(_)));
    match hub.at_turn_end() {
        TurnEnd::Ended(ended) => assert_eq!(ended.id, task.id),
        other => panic!("not ended: {other:?}"),
    }
    assert!(hub.list().is_empty());
    assert_eq!(hub.at_turn_end(), TurnEnd::Pass, "no loop: nothing to say");
}

#[tokio::test]
async fn a_wakeup_sustains_a_self_paced_loop_across_turns() {
    let (hub, now, mut queue) = hub();
    hub.start("until green", Pace::SelfPaced).unwrap();
    for turn in 1..=3_u64 {
        // The run's turn schedules the next before it ends: no reminder.
        hub.wake_in(2 * MIN, None).unwrap();
        assert!(hub.armed());
        assert_eq!(hub.at_turn_end(), TurnEnd::Pass, "turn {turn}");
        now.store(T0 + turn * 2 * MIN, Ordering::Relaxed);
        hub.fire_due(false);
        assert_eq!(runs(&mut queue), 1, "turn {turn}");
        assert!(!hub.armed(), "fired: the model schedules the next");
    }
    // A reminder answered by a wakeup starts the count over.
    assert!(matches!(hub.at_turn_end(), TurnEnd::Remind(_)));
    hub.wake_in(MIN, None).unwrap();
    assert_eq!(hub.at_turn_end(), TurnEnd::Pass);
    assert_eq!(hub.list()[0].runs, 4);
}

#[tokio::test]
async fn a_wakeup_with_no_loop_starts_one_and_stop_ends_it() {
    let (hub, _, _queue) = hub();
    let (task, started) = hub.wake_in(5 * MIN, Some("re-check the score")).unwrap();
    assert!(started);
    assert_eq!(task.prompt, "re-check the score");
    let (again, started) = hub.wake_in(MIN, None).unwrap();
    assert!(!started);
    assert_eq!((again.id, again.prompt), (task.id, task.prompt));
    assert!(hub.stop_self_paced().is_some());
    assert!(hub.list().is_empty());
}

#[tokio::test]
async fn one_self_paced_loop_at_a_time_and_a_cap_on_all() {
    let (hub, _, _queue) = hub();
    let (first, _) = hub.start("a", Pace::SelfPaced).unwrap();
    let (_, replaced) = hub.start("b", Pace::SelfPaced).unwrap();
    assert_eq!(replaced.map(|t| t.id), Some(first.id));
    while hub.list().len() < MAX_LOOPS {
        hub.start("c", Pace::Every(MIN)).unwrap();
    }
    assert_eq!(hub.start("d", Pace::Every(MIN)), Err(TooMany));
    // A self-paced one replaces the one there was: it still fits.
    assert!(hub.start("e", Pace::SelfPaced).is_ok());
    assert_eq!(hub.stop_all(), MAX_LOOPS);
}
