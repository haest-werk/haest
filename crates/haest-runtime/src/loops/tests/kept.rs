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
    hub.start("fixed", Cadence::Every(5 * MIN)).unwrap();
    hub.wake_in(10 * MIN, Some("self-paced")).unwrap();
    hub.schedule("cron", Cron::parse("7 * * * *").unwrap(), true)
        .unwrap();
    let (gone, _) = hub.start("stopped", Cadence::Every(MIN)).unwrap();
    hub.stop(&gone.id).unwrap();
    now.store(T0 + 5 * MIN, Ordering::Relaxed);
    hub.fire_due();
    assert_eq!(runs(&mut queue), 1, "the fixed loop's run");

    // A new process: the same records, a hub with none yet, the same time.
    let (again, again_now, _queue) = kept_hub(&MemoryRunStore::new());
    again_now.store(T0 + 5 * MIN, Ordering::Relaxed);
    let restored = again.restore(&records(&store), Resumed::Running);
    assert!(restored.missed.is_empty() && restored.unreadable == 0);
    let ids: Vec<String> = again.list().into_iter().map(|t| t.id).collect();
    assert_eq!(ids, ["loop-1", "loop-2", "loop-3"], "the stopped one ended");
    // Its run went into the old process's inbox: nothing is unread now.
    hub.turn_over();
    assert_eq!(again.list(), hub.list(), "each as it stood");
    // Ids go on past every one used, the ended loop's too.
    let (next, _) = again.start("new", Cadence::Every(MIN)).unwrap();
    assert_eq!(next.id, "loop-5");
}

/// D107: a run due while nothing ran is made once at the first idle tick
/// (Claude Code's catch-up of a recurring job, verified live); a one-shot
/// loop that came due is ended unrun and handed to the model to ask.
#[tokio::test]
async fn a_resume_makes_one_run_for_what_it_missed_and_asks_about_a_missed_one_shot() {
    let store = MemoryRunStore::new();
    let (hub, _, _queue) = kept_hub(&store);
    hub.start("fixed", Cadence::Every(5 * MIN)).unwrap();
    hub.wake_in(10 * MIN, Some("self-paced")).unwrap();
    hub.schedule("hourly", Cron::parse("7 * * * *").unwrap(), true)
        .unwrap();
    hub.schedule("remind", Cron::parse("30 9 15 1 *").unwrap(), false)
        .unwrap();

    // The process was down three hours.
    let (again, now, mut queue) = kept_hub(&store);
    now.store(T0 + 180 * MIN, Ordering::Relaxed);
    let restored = again.restore(&records(&store), Resumed::Running);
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
    let restored = third.restore(&records(&store), Resumed::Running);
    assert!(restored.missed.is_empty());
    assert_eq!(runs(&mut third_queue), 0);
}

#[tokio::test]
async fn a_loop_whose_life_ended_meanwhile_runs_its_last_run_at_the_resume() {
    let store = MemoryRunStore::new();
    let (hub, _, _queue) = kept_hub(&store);
    hub.start("fixed", Cadence::Every(60 * MIN)).unwrap();
    let (again, now, mut queue) = kept_hub(&store);
    now.store(T0 + 2 * LOOP_LIFE_MS, Ordering::Relaxed);
    again.restore(&records(&store), Resumed::Running);
    again.fire_due();
    let last = queue.take(&control()).expect("the last run");
    assert!(format!("{:?}", last.parts()).contains("its last run"));
    assert!(again.list().is_empty());
    let (third, _, _q) = kept_hub(&MemoryRunStore::new());
    third.restore(&records(&store), Resumed::Running);
    assert!(third.list().is_empty(), "its end was recorded");
}

#[tokio::test]
async fn without_records_nothing_is_kept_and_a_bad_record_is_skipped() {
    let (hub, _, _queue) = hub();
    assert!(!hub.durable());
    hub.start("fixed", Cadence::Every(MIN)).unwrap();

    let store = MemoryRunStore::new();
    let (kept, _, _queue) = kept_hub(&store);
    kept.start("fixed", Cadence::Every(MIN)).unwrap();
    let mut recs = records(&store);
    let mut bad = recs[0].clone();
    bad.call_id = "loop-7".into();
    bad.key = RunKey::new("loops").effect_key("loop-7");
    bad.state = serde_json::json!({"kept": {"prompt": 1}});
    recs.push(bad);
    let (again, _, _queue) = kept_hub(&MemoryRunStore::new());
    let restored = again.restore(&recs, Resumed::Running);
    assert_eq!((restored.going_on.len(), restored.unreadable), (1, 1));
    // Another tool's records under another key are not loops.
    let other = ToolRecord::new(
        RunKey::new("s1/1").effect_key("c1"),
        "c1",
        serde_json::json!({}),
    );
    let (none, _, _queue) = kept_hub(&MemoryRunStore::new());
    assert_eq!(none.restore(&[other], Resumed::Running).unreadable, 0);
    assert!(none.list().is_empty());
}

/// Under `-p` (a host that settles when idle) a resume brings every loop
/// back dormant: listed, never run, never keeping the host waiting, and
/// nothing recorded (a missed one-shot is not ended), so a later resume
/// without `-p` finds them as they were. Claude Code's `-p --resume` runs
/// no job either.
#[tokio::test]
async fn a_print_mode_resume_keeps_every_loop_dormant() {
    let store = MemoryRunStore::new();
    let (hub, _, _queue) = kept_hub(&store);
    hub.start("fixed", Cadence::Every(5 * MIN)).unwrap();
    hub.schedule("remind", Cron::parse("30 9 15 1 *").unwrap(), false)
        .unwrap();
    hub.start("until green", Cadence::SelfPaced).unwrap();
    let written = store.lines(&RunKey::new("loops")).len();

    let (dormant, now, mut queue) = kept_hub(&store);
    now.store(T0 + 180 * MIN, Ordering::Relaxed);
    let restored = dormant.restore(&records(&store), Resumed::Dormant);
    assert_eq!((restored.going_on.len(), restored.missed.len()), (3, 0));
    assert_eq!(dormant.list().len(), 3, "listed");
    assert!(!dormant.armed(), "nothing keeps -p waiting");
    assert_eq!(dormant.next_due_in(), None);
    dormant.fire_due();
    assert_eq!(runs(&mut queue), 0, "nothing runs");
    assert_eq!(dormant.at_turn_end(), TurnEnd::Pass, "nor is reminded");
    assert_eq!(
        store.lines(&RunKey::new("loops")).len(),
        written,
        "nor recorded"
    );
    let listed = crate::loops::command::listed(&dormant);
    assert_eq!(
        listed.matches(crate::loops::text::DORMANT).count(),
        3,
        "{listed}"
    );
    // A wakeup the model asks for in that run does run, and is recorded.
    dormant.wake_in(MIN, None).unwrap();
    assert!(dormant.armed());
    assert_eq!(store.lines(&RunKey::new("loops")).len(), written + 1);

    // A resume without -p goes on with them, the missed one-shot asked about.
    let (again, now, _queue) = kept_hub(&store);
    now.store(T0 + 180 * MIN, Ordering::Relaxed);
    let restored = again.restore(&records(&store), Resumed::Running);
    assert_eq!(restored.missed.len(), 1);
}

/// A skipped slot writes nothing; a run writes the loop's state but not its
/// prompt again (only a start or a changed prompt carries it), and a
/// resume still reads the prompt back.
#[tokio::test]
async fn a_run_records_no_prompt_and_a_skipped_slot_records_nothing() {
    let store = MemoryRunStore::new();
    let (hub, now, _queue) = kept_hub(&store);
    hub.start("a long prompt", Cadence::Every(MIN)).unwrap();
    let lines = || store.lines(&RunKey::new("loops"));
    assert_eq!(lines().len(), 1);
    now.store(T0 + MIN, Ordering::Relaxed);
    hub.fire_due();
    assert_eq!(lines().len(), 2, "the run");
    assert!(!lines()[1].contains("a long prompt"), "{}", lines()[1]);
    now.store(T0 + 2 * MIN, Ordering::Relaxed);
    hub.fire_due();
    assert_eq!(lines().len(), 2, "the unread skip wrote nothing");

    let (again, _, _queue) = kept_hub(&MemoryRunStore::new());
    again.restore(&records(&store), Resumed::Running);
    assert_eq!(again.list()[0].prompt, "a long prompt");
    assert_eq!(again.list()[0].runs, 2);

    // The self-paced loop's prompt is written again only when it changes.
    hub.wake_in(MIN, Some("watch")).unwrap();
    let n = lines().len();
    hub.wake_in(MIN, Some("watch")).unwrap();
    assert!(!lines()[n].contains("watch"), "unchanged: {}", lines()[n]);
    hub.wake_in(MIN, Some("watch closer")).unwrap();
    assert!(lines()[n + 1].contains("watch closer"));
}

/// What a newer haest or an edited file wrote is checked as it is read: a
/// fixed loop under a minute, a cron expression that no longer reads, a
/// record with no prompt to go on; and an unreadable newer record skips its
/// loop rather than bring back an older state.
#[tokio::test]
async fn records_that_do_not_read_as_a_loop_skip_the_loop() {
    let store = MemoryRunStore::new();
    let (hub, _, _queue) = kept_hub(&store);
    hub.start("fixed", Cadence::Every(MIN)).unwrap();
    hub.start("other", Cadence::Every(MIN)).unwrap();
    let mut recs = records(&store);
    let bad = |id: &str, state: serde_json::Value| {
        ToolRecord::new(RunKey::new("loops").effect_key(id), id, state)
    };
    let kept = |pace: serde_json::Value| serde_json::json!({"kept": {"prompt": "p", "pace": pace, "expires": T0 + LOOP_LIFE_MS, "next": T0, "runs": 1}});
    recs.push(bad(
        "loop-7",
        kept(serde_json::json!({"kind": "every", "ms": 0})),
    ));
    recs.push(bad(
        "loop-8",
        kept(serde_json::json!({"kind": "cron", "cron": "61 * * * *", "recurring": true})),
    ));
    recs.push(bad("loop-9", serde_json::json!({"kept": {"pace": {"kind": "self_paced"}, "expires": 1, "next": null, "runs": 1}})));
    // A newer record of loop-2 this haest cannot read.
    recs.push(bad(
        "loop-2",
        serde_json::json!({"kept": {"pace": {"kind": "lunar"}}}),
    ));
    recs.push(bad("loop-9", serde_json::json!("ended")));
    // A fixed loop with no next run would never run again.
    let mut never = kept(serde_json::json!({"kind": "every", "ms": MIN}));
    never["kept"]["next"] = serde_json::Value::Null;
    recs.push(bad("loop-10", never));
    let (again, _, _queue) = kept_hub(&MemoryRunStore::new());
    let restored = again.restore(&recs, Resumed::Running);
    let ids: Vec<String> = again.list().into_iter().map(|t| t.id).collect();
    assert_eq!(ids, ["loop-1"]);
    assert_eq!(restored.unreadable, 4, "loops, not records: 2, 7, 8, 10");
}

/// Ids and counts read from a file can be anything: the largest id makes
/// the next loop refused, never wrapped onto a kept one, and a run count at
/// its top stays there.
#[tokio::test]
async fn ids_and_runs_at_their_top_neither_wrap_nor_panic() {
    let top = |id: &str| {
        ToolRecord::new(
            RunKey::new("loops").effect_key(id),
            id,
            serde_json::json!({"kept": {"prompt": "p", "pace": {"kind": "every", "ms": MIN}, "expires": T0 + LOOP_LIFE_MS, "next": T0, "runs": u32::MAX}}),
        )
    };
    let (hub, _, _queue) = kept_hub(&MemoryRunStore::new());
    hub.restore(&[top("loop-4294967295")], Resumed::Running);
    assert!(hub.start("next", Cadence::Every(MIN)).is_err());
    hub.fire_due();
    assert_eq!(hub.list()[0].runs, u32::MAX);
}

/// The machine's own zone reads a minute expression a minute on.
#[test]
fn the_local_zone_finds_the_next_minute() {
    let cron = Cron::parse("* * * * *").unwrap();
    let next = Zone::Local.next(&cron, T0 + 30_000).unwrap();
    assert_eq!(next, T0 + MIN);
}
