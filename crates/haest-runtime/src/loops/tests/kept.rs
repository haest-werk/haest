//! T184 / PLAN D107: every loop kept in the run store with durable turns
//! on, and a resume's hub bringing them back, missed runs by the rule.

use std::sync::{Arc, atomic::Ordering};

use chrono::FixedOffset;
use haest_core::{
    run::{MemoryRunStore, RunKey, RunStoreRef, ToolRecord},
    session::SessionRecord,
};

use super::*;

/// A UTC hub keeping its loops in `store`.
fn kept_hub(store: &MemoryRunStore) -> (LoopHub, Arc<std::sync::atomic::AtomicU64>, InboxQueue) {
    let (hub, now, queue) = hub();
    let hub = hub
        .with_zone(FixedOffset::east_opt(0).unwrap())
        .with_records(RunStoreRef::new(store.clone()));
    (hub, now, queue)
}

/// The loops' records in `store`, as a resume reads them back.
fn records(store: &MemoryRunStore) -> Vec<ToolRecord> {
    store
        .lines(&RunKey::new("loops"))
        .iter()
        .filter_map(|line| match serde_json::from_str(line) {
            Ok(SessionRecord::ToolState {
                key,
                call_id,
                state,
                t,
            }) => {
                let mut r = ToolRecord::new(key, call_id, state);
                r.t = t;
                Some(r)
            }
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn every_change_to_a_loop_is_recorded_and_a_resume_brings_them_back() {
    let store = MemoryRunStore::new();
    let (hub, now, mut queue) = kept_hub(&store);
    assert!(hub.durable());
    hub.start("fixed", Pace::Every(5 * MIN)).unwrap();
    hub.wake_in(10 * MIN, Some("self-paced")).unwrap();
    hub.schedule("cron", Cron::parse("7 * * * *").unwrap(), true)
        .unwrap();
    let (gone, _) = hub.start("stopped", Pace::Every(MIN)).unwrap();
    hub.stop(&gone.id).unwrap();
    now.store(T0 + 5 * MIN, Ordering::Relaxed);
    hub.fire_due();
    assert_eq!(runs(&mut queue), 1, "the fixed loop's run");

    // A new process: the same records, a hub with none yet, the same time.
    let (again, again_now, _queue) = kept_hub(&MemoryRunStore::new());
    again_now.store(T0 + 5 * MIN, Ordering::Relaxed);
    let restored = again.restore(&records(&store));
    assert!(restored.missed.is_empty() && restored.unreadable == 0);
    let ids: Vec<String> = again.list().into_iter().map(|t| t.id).collect();
    assert_eq!(ids, ["loop-1", "loop-2", "loop-3"], "the stopped one ended");
    // Its run went into the old process's inbox: nothing is unread now.
    hub.turn_over();
    assert_eq!(again.list(), hub.list(), "each as it stood");
    // Ids go on past every one used, the ended loop's too.
    let (next, _) = again.start("new", Pace::Every(MIN)).unwrap();
    assert_eq!(next.id, "loop-5");
}

/// D107: a run due while nothing ran is made once at the first idle tick
/// (Claude Code's catch-up of a recurring job, verified live); a one-shot
/// loop that came due is ended unrun and handed to the model to ask.
#[tokio::test]
async fn a_resume_makes_one_run_for_what_it_missed_and_asks_about_a_missed_one_shot() {
    let store = MemoryRunStore::new();
    let (hub, _, _queue) = kept_hub(&store);
    hub.start("fixed", Pace::Every(5 * MIN)).unwrap();
    hub.wake_in(10 * MIN, Some("self-paced")).unwrap();
    hub.schedule("hourly", Cron::parse("7 * * * *").unwrap(), true)
        .unwrap();
    hub.schedule("remind", Cron::parse("30 9 15 1 *").unwrap(), false)
        .unwrap();

    // The process was down three hours.
    let (again, now, mut queue) = kept_hub(&store);
    now.store(T0 + 180 * MIN, Ordering::Relaxed);
    let restored = again.restore(&records(&store));
    assert_eq!(restored.going_on.len(), 3);
    assert_eq!(restored.missed.len(), 1);
    let asked = queue
        .take(&control())
        .expect("the missed one-shot, for the model");
    let asked = format!("{:?}", asked.parts());
    assert!(asked.contains("Do NOT run the prompt yet"), "{asked}");
    assert!(asked.contains("remind"), "{asked}");

    again.fire_due();
    assert_eq!(runs(&mut queue), 3, "one run each, not one per slot missed");
    let fixed = &again.list()[0];
    assert_eq!(fixed.next, Some(T0 + 185 * MIN), "then on its slots");
    assert_eq!(again.list()[2].next, Some(T0 + 187 * MIN));

    // The one-shot's end is recorded: a second resume does not ask again.
    let (third, third_now, mut third_queue) = kept_hub(&MemoryRunStore::new());
    third_now.store(T0 + 181 * MIN, Ordering::Relaxed);
    let restored = third.restore(&records(&store));
    assert!(restored.missed.is_empty());
    assert_eq!(runs(&mut third_queue), 0);
}

#[tokio::test]
async fn a_loop_whose_life_ended_meanwhile_runs_its_last_run_at_the_resume() {
    let store = MemoryRunStore::new();
    let (hub, _, _queue) = kept_hub(&store);
    hub.start("fixed", Pace::Every(60 * MIN)).unwrap();
    let (again, now, mut queue) = kept_hub(&store);
    now.store(T0 + 2 * LOOP_LIFE_MS, Ordering::Relaxed);
    again.restore(&records(&store));
    again.fire_due();
    let last = queue.take(&control()).expect("the last run");
    assert!(format!("{:?}", last.parts()).contains("its last run"));
    assert!(again.list().is_empty());
    let (third, _, _q) = kept_hub(&MemoryRunStore::new());
    third.restore(&records(&store));
    assert!(third.list().is_empty(), "its end was recorded");
}

#[tokio::test]
async fn without_records_nothing_is_kept_and_a_bad_record_is_skipped() {
    let (hub, _, _queue) = hub();
    assert!(!hub.durable());
    hub.start("fixed", Pace::Every(MIN)).unwrap();

    let store = MemoryRunStore::new();
    let (kept, _, _queue) = kept_hub(&store);
    kept.start("fixed", Pace::Every(MIN)).unwrap();
    let mut recs = records(&store);
    let mut bad = recs[0].clone();
    bad.call_id = "loop-7".into();
    bad.key = RunKey::new("loops").effect_key("loop-7");
    bad.state = serde_json::json!({"kept": {"prompt": 1}});
    recs.push(bad);
    let (again, _, _queue) = kept_hub(&MemoryRunStore::new());
    let restored = again.restore(&recs);
    assert_eq!((restored.going_on.len(), restored.unreadable), (1, 1));
    // Another tool's records under another key are not loops.
    let other = ToolRecord::new(
        RunKey::new("s1/1").effect_key("c1"),
        "c1",
        serde_json::json!({}),
    );
    let (none, _, _queue) = kept_hub(&MemoryRunStore::new());
    assert_eq!(none.restore(&[other]).unreadable, 0);
    assert!(none.list().is_empty());
}
