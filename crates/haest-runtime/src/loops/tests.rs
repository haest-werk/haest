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

/// How many runs wait in the inbox, taken and read by a turn.
fn runs(queue: &mut InboxQueue) -> usize {
    let input = queue.take(&control());
    let parts = input.iter().flat_map(|input| input.parts());
    parts.map(|part| queue.letters().read(part.text())).count()
}

#[tokio::test]
async fn a_fixed_loop_runs_on_its_slots_and_makes_none_up() {
    let (hub, now, mut queue) = hub();
    let (task, _) = hub.start("check", Cadence::Every(5 * MIN)).unwrap();
    assert_eq!(task.runs, 1, "the first run is the caller's, now");
    assert!(hub.armed());
    assert_eq!(hub.next_due_in(), Some(5 * MIN));

    hub.fire_due();
    assert_eq!(runs(&mut queue), 0, "nothing due yet");

    now.store(T0 + 5 * MIN, Ordering::Relaxed);
    hub.fire_due();
    assert_eq!(runs(&mut queue), 1);

    // A long turn held the session past three slots: one run, then the next slot.
    now.store(T0 + 27 * MIN, Ordering::Relaxed);
    hub.fire_due();
    assert_eq!(runs(&mut queue), 1);
    assert_eq!(hub.next_due_in(), Some(3 * MIN));
    assert_eq!(hub.list()[0].runs, 3);
}

/// A run nobody's turn has read yet (the gate holds it for the human)
/// keeps its loop's later slots from piling up behind it.
#[tokio::test]
async fn a_fixed_loops_slots_are_skipped_while_its_last_run_is_unread() {
    let (hub, now, mut queue) = hub();
    hub.start("check", Cadence::Every(MIN)).unwrap();
    now.store(T0 + MIN, Ordering::Relaxed);
    hub.fire_due();
    now.store(T0 + 2 * MIN, Ordering::Relaxed);
    hub.fire_due();
    assert_eq!(runs(&mut queue), 1, "the second slot was skipped");
    assert_eq!(hub.list()[0].runs, 2, "a skipped run is not counted");
    assert_eq!(hub.next_due_in(), Some(MIN), "the next slot is still kept");

    // Any turn that took it in read it: the next slot runs.
    now.store(T0 + 3 * MIN, Ordering::Relaxed);
    hub.fire_due();
    assert_eq!(runs(&mut queue), 1);
}

/// T196: what a loop sent and no turn read goes with it, and nothing of
/// another's.
#[tokio::test]
async fn a_loop_that_is_stopped_takes_its_waiting_run_along() {
    let (hub, now, mut queue) = hub();
    let (gone, _) = hub.start("gone", Cadence::Every(MIN)).unwrap();
    hub.start("stays", Cadence::Every(MIN)).unwrap();
    now.store(T0 + MIN, Ordering::Relaxed);
    hub.fire_due();
    hub.stop(&gone.id).unwrap();
    assert_eq!(runs(&mut queue), 1, "only the other's");

    // A self-paced one, and a one-shot whose run was its end, at a /clear.
    hub.stop_all();
    hub.wake_in(MIN, Some("watch")).unwrap();
    hub.schedule("once", Cron::parse("* * * * *").unwrap(), false)
        .unwrap();
    now.store(T0 + 3 * MIN, Ordering::Relaxed);
    hub.fire_due();
    hub.stop_all();
    assert_eq!(runs(&mut queue), 0, "a fresh conversation has none of them");
}

#[tokio::test]
async fn a_loop_runs_once_more_after_its_life_and_ends() {
    let (hub, now, mut queue) = hub();
    hub.start("check", Cadence::Every(60 * MIN)).unwrap();
    now.store(T0 + LOOP_LIFE_MS, Ordering::Relaxed);
    hub.fire_due();
    assert_eq!(runs(&mut queue), 1, "the last run");
    assert!(hub.list().is_empty());
    assert!(!hub.armed());

    // A self-paced one too, at its first wakeup past its life.
    hub.start("watch", Cadence::SelfPaced).unwrap();
    hub.wake_in(60_000, None).unwrap();
    now.store(T0 + 2 * LOOP_LIFE_MS, Ordering::Relaxed);
    hub.fire_due();
    assert_eq!(runs(&mut queue), 1);
    assert!(hub.list().is_empty());
}

#[tokio::test]
async fn an_unscheduled_self_paced_loop_is_reminded_once_then_ended() {
    let (hub, _, _queue) = hub();
    let (task, _) = hub.start("until green", Cadence::SelfPaced).unwrap();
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
    hub.start("until green", Cadence::SelfPaced).unwrap();
    for turn in 1..=3_u64 {
        // The run's turn schedules the next before it ends: no reminder.
        hub.wake_in(2 * MIN, None).unwrap();
        assert!(hub.armed());
        assert_eq!(hub.at_turn_end(), TurnEnd::Pass, "turn {turn}");
        now.store(T0 + turn * 2 * MIN, Ordering::Relaxed);
        hub.fire_due();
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
    let (first, _) = hub.start("a", Cadence::SelfPaced).unwrap();
    let (_, replaced) = hub.start("b", Cadence::SelfPaced).unwrap();
    assert_eq!(replaced.map(|t| t.id), Some(first.id));
    while hub.list().len() < MAX_LOOPS {
        hub.start("c", Cadence::Every(MIN)).unwrap();
    }
    assert_eq!(hub.start("d", Cadence::Every(MIN)), Err(TooMany));
    // A self-paced one replaces the one there was: it still fits.
    assert!(hub.start("e", Cadence::SelfPaced).is_ok());
    assert_eq!(hub.stop_all(), MAX_LOOPS);
}

/// `ScheduleWakeup` called with `input`, on `hub`.
async fn wakeup(hub: &LoopHub, input: serde_json::Value) -> Result<String, String> {
    let serde_json::Value::Object(input) = input else {
        panic!("not an object: {input}");
    };
    use haest_core::tool::Tool as _;
    let ctx = haest_core::tool::ToolContext::new("/w", Arc::new(ShutWorkspace));
    match wakeup::ScheduleWakeupTool(hub.clone())
        .execute(input, &ctx)
        .await
    {
        Ok(out) if !out.is_error => Ok(out.content),
        Ok(out) => Err(out.content),
        Err(e) => Err(e.to_string()),
    }
}

#[tokio::test]
async fn schedule_wakeup_clamps_its_delay_and_drops_a_loop_command() {
    let (hub, _, _queue) = hub();
    let said = wakeup(
        &hub,
        serde_json::json!({"delaySeconds": 5, "prompt": "  /loop  watch it  "}),
    )
    .await
    .unwrap();
    assert!(said.contains("started"), "{said}");
    assert_eq!(hub.next_due_in(), Some(MIN), "clamped up to a minute");
    assert_eq!(hub.list()[0].prompt, "watch it");

    wakeup(&hub, serde_json::json!({"delaySeconds": 1e9}))
        .await
        .unwrap();
    assert_eq!(hub.next_due_in(), Some(60 * MIN), "clamped down to an hour");
    assert_eq!(hub.list()[0].prompt, "watch it", "kept when left out");
    wakeup(
        &hub,
        serde_json::json!({"delaySeconds": 60, "prompt": " /loop "}),
    )
    .await
    .unwrap();
    assert_eq!(
        hub.list()[0].prompt,
        "watch it",
        "a bare /loop is no prompt"
    );
}

#[tokio::test]
async fn schedule_wakeup_refuses_what_it_cannot_schedule() {
    let (hub, _, _queue) = hub();
    let no_delay = wakeup(&hub, serde_json::json!({"prompt": "watch"})).await;
    assert!(no_delay.is_err(), "{no_delay:?}");
    let no_prompt = wakeup(&hub, serde_json::json!({"delaySeconds": 60})).await;
    assert!(no_prompt.is_err(), "no loop and no prompt: {no_prompt:?}");
    assert!(hub.list().is_empty());

    let said = wakeup(&hub, serde_json::json!({"stop": true}))
        .await
        .unwrap();
    assert!(said.contains("nothing to stop"), "{said}");
    wakeup(
        &hub,
        serde_json::json!({"delaySeconds": 60, "prompt": "watch"}),
    )
    .await
    .unwrap();
    wakeup(&hub, serde_json::json!({"stop": true, "delaySeconds": 60}))
        .await
        .unwrap();
    assert!(hub.list().is_empty(), "stop wins over the rest");
}

mod cron;
mod kept;
