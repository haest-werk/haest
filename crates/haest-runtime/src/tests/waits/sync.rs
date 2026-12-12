//! What a wake reads before it writes: memory brought up to date with the
//! session file. A read that fails then writes nothing and says so
//! (`WakeError::Read`); a wake another writer already put in the file is
//! found; a waiting run only the file holds is reloaded; and typed input
//! over a run the file shows ended runs as a turn of its own.

use std::sync::atomic::{AtomicBool, Ordering};

use haest_core::fs::Fs;
use serde_json::Value;

use super::{
    fills::{Fills, goes_on_with, one_wake, waiting_on_go},
    *,
};

/// A disk with room that misbehaves only as the test arms it.
fn fills() -> Fills {
    Fills::new(&Arc::new(AtomicBool::new(false)))
}

/// `record`, a record of the waiting run, lands in the file behind
/// memory's back (another writer).
async fn plant(rt: &Runtime<Recorded>, mem: &MemFs, record: Value) {
    let path = rt.hooks().store().path().to_path_buf();
    let line = format!("{record}\n");
    mem.append(&path, line.as_bytes()).await.unwrap();
}

/// A wake for "go" with `{"build": 7}` on the waiting run.
fn earlier_wake(rt: &Runtime<Recorded>) -> Value {
    let waiting = rt.waiting().unwrap();
    let key = waiting.run.effect_key(&waiting.call_id);
    json!({
        "type": "tool_state", "t": 999, "key": key.as_str(), "callId": waiting.call_id,
        "state": {"wait": "event", "event": "go", "payload": {"build": 7}},
    })
}

/// The wake's sync cannot read the file: nothing is written, and it says
/// so (`WakeError::Read`), so its sender may send it again. Once reads
/// work, the same event is written once and the turn goes on with it.
#[tokio::test]
async fn a_wake_whose_sync_cannot_read_writes_nothing() {
    let fs = fills();
    let fail_reads = fs.fail_reads.clone();
    let (mut rt, model, mem) = waiting_on_go(fs).await;

    fail_reads.store(usize::MAX, Ordering::SeqCst);
    let woke = rt.wake("go", json!({"build": 7})).await;
    assert!(matches!(woke, Err(WakeError::Read(_))), "{woke:?}");
    assert!(rt.waiting().is_some_and(|w| !w.woken), "still waiting");

    fail_reads.store(0, Ordering::SeqCst);
    rt.wake("go", json!({"build": 8})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    one_wake(&rt, &mem, 8).await;
    goes_on_with(&mut rt, &model, 8).await;
}

/// A wake record is already in the file while memory still waits. The
/// wake's sync finds it: no write is attempted, the answer is the state
/// (`Woken`), not a disk failure, and the turn goes on with that record.
#[tokio::test]
async fn an_earlier_wake_in_the_file_is_found_by_the_sync_and_answered_woken() {
    let (mut rt, model, mem) = waiting_on_go(fills()).await;
    plant(&rt, &mem, earlier_wake(&rt)).await;

    let woke = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(woke, Err(WakeError::Woken)), "{woke:?}");
    assert!(rt.waiting().is_some_and(|w| w.woken), "synced");
    one_wake(&rt, &mem, 7).await;
    goes_on_with(&mut rt, &model, 7).await;
}

/// An earlier wake is in the file and the sync read fails once: whether
/// it is there is unknown, so nothing is written (a blind write would
/// leave two wake records). Once reads work, the sync finds it.
#[tokio::test]
async fn a_wake_whose_sync_fails_writes_no_second_record_over_an_earlier_wake() {
    let fs = fills();
    let fail_reads = fs.fail_reads.clone();
    let (mut rt, _model, mem) = waiting_on_go(fs).await;
    plant(&rt, &mem, earlier_wake(&rt)).await;

    fail_reads.store(1, Ordering::SeqCst);
    let woke = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(woke, Err(WakeError::Read(_))), "{woke:?}");
    assert!(rt.waiting().is_some_and(|w| !w.woken), "memory unchanged");
    let again = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(again, Err(WakeError::Woken)), "{again:?}");
    one_wake(&rt, &mem, 7).await;
}

/// The arming read at the waiting turn's end fails, so memory holds no
/// waiting run while the file does. A wake reloads from the file: a wrong
/// event is refused there and writes nothing, the right one wakes.
#[tokio::test]
async fn a_wake_reloads_a_waiting_run_the_failed_arm_left_only_in_the_file() {
    let mut fs = fills();
    fs.fail_reads_after = Some((r#""wait":"waiting""#, 1));
    let (mut rt, model, mem) = waiting_on_go(fs).await;
    assert!(rt.waiting().is_none(), "memory holds nothing");

    let wrong = rt.wake("stop", json!({"build": 9})).await;
    assert!(
        matches!(wrong, Err(WakeError::OtherEvent { .. })),
        "{wrong:?}"
    );
    rt.wake("go", json!({"build": 7})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    one_wake(&rt, &mem, 7).await;
    goes_on_with(&mut rt, &model, 7).await;
}

/// Memory holds no waiting run and the reload cannot read the file: the
/// wake writes nothing and says so (`WakeError::Read`), where an empty
/// answer ("nothing waits") would drop the event. Sent again once the
/// file reads, it wakes the turn.
#[tokio::test]
async fn a_reload_that_cannot_read_writes_nothing() {
    let mut fs = fills();
    fs.fail_reads_after = Some((r#""wait":"waiting""#, 1));
    let fail_reads = fs.fail_reads.clone();
    let (mut rt, model, mem) = waiting_on_go(fs).await;

    fail_reads.store(1, Ordering::SeqCst);
    let woke = rt.wake("go", json!({"build": 7})).await;
    assert!(matches!(woke, Err(WakeError::Read(_))), "{woke:?}");
    rt.wake("go", json!({"build": 7})).await.unwrap();
    one_wake(&rt, &mem, 7).await;
    goes_on_with(&mut rt, &model, 7).await;
}

/// Memory says the turn waits, but the file shows its run ended. The
/// wake's sync finds nothing waiting, and the human's input runs as a
/// turn of its own. Steered into the ended run, it came back unread with
/// the run's stored end and no model call.
#[tokio::test]
async fn input_over_a_run_the_file_shows_ended_runs_as_its_own_turn() {
    let (mut rt, model, mem) = waiting_on_go(fills()).await;
    let run = rt.waiting().unwrap().run.as_str().to_string();
    let ended = json!({"type": "run_end", "t": 999, "key": run, "stopReason": "end_turn"});
    plant(&rt, &mem, ended).await;

    let end = rt.human_turn("typed", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
    assert!(!end.input_unread, "{end:?}");
    assert!(rt.waiting().is_none(), "nothing waits");
    let asked = format!("{:?}", model.requests()[1].messages.last());
    assert!(asked.contains("typed"), "{asked}");
}

/// The human types over a turn that waits and the wake's sync cannot read
/// the file: nothing is written, the input comes back unread with no
/// model call, and the turn still waits. Once the file reads, the same
/// input ends the wait and is read.
#[tokio::test]
async fn typed_input_whose_sync_cannot_read_comes_back_unread() {
    let fs = fills();
    let fail_reads = fs.fail_reads.clone();
    let (mut rt, model, _mem) = waiting_on_go(fs).await;

    fail_reads.store(1, Ordering::SeqCst);
    let end = rt.human_turn("typed", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::Error, "{end:?}");
    assert!(end.input_unread, "{end:?}");
    assert!(rt.waiting().is_some_and(|w| !w.woken), "it still waits");
    assert_eq!(model.requests().len(), 1, "no model call");

    let end = rt.human_turn("typed", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
    assert_eq!(model.requests().len(), 2, "the input was read");
}
