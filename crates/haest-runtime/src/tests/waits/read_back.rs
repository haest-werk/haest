//! T91: a wake whose record and the session file disagree for a while: a
//! read back that fails once or for good, a record lost or landed against
//! its write's report, a sync that cannot read, an earlier wake already in
//! the file, and a waiting run only the file holds. The file is the truth,
//! and a wake is never written twice.

use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use haest_core::fs::Fs;

use super::{
    fills::{Fills, over},
    *,
};

/// A disk with room that misbehaves only as the test arms it.
fn fills() -> Fills {
    Fills::new(&Arc::new(AtomicBool::new(false)))
}

/// The session file's text, read past any injected failure.
async fn file_text(mem: &MemFs, path: &Path) -> String {
    String::from_utf8_lossy(&mem.read(path).await.unwrap()).into_owned()
}

/// A wake for "go" with `{"build": 7}` lands in the file behind
/// memory's back (another writer); the file's path.
async fn plant_earlier_wake(rt: &Runtime<Recorded>, mem: &MemFs) -> PathBuf {
    let waiting = rt.waiting().unwrap();
    let key = waiting.run.effect_key(&waiting.call_id);
    let earlier = json!({
        "type": "tool_state", "t": 999, "key": key.as_str(), "callId": waiting.call_id,
        "state": {"wait": "event", "event": "go", "payload": {"build": 7}},
    });
    let path = rt.hooks().store().path().to_path_buf();
    mem.append(&path, format!("{earlier}\n").as_bytes())
        .await
        .unwrap();
    path
}

/// The woken turn goes on, and its Wait call's result holds `payload`.
async fn goes_on_with(rt: &mut Runtime<Recorded>, model: &ScriptedProvider, payload: &str) {
    let input = rt.next_agent_turn().expect("goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert!(wait_result(&model.requests()[1]).contains(payload));
}

/// The wake record lands but the first read-back read fails. The retry
/// reads it, the turn wakes, and no second wake record is written (a
/// second wake is refused as already woken). The failure is armed when
/// the wake record lands, so the sync before the write still passes and
/// read-back attempt 1 takes it.
#[tokio::test]
async fn a_wake_whose_read_back_fails_once_still_wakes() {
    let mut fs = fills();
    fs.fail_reads_after = Some((r#""wait":"event""#, 1));
    let mem = fs.fs.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let mut rt = over(fs, &model).await;
    turn_that_waits(&mut rt).await;

    rt.wake("go", json!({"build": 7})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    let again = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(again, Err(WakeError::Woken)), "{again:?}");
    let file = file_text(&mem, rt.hooks().store().path()).await;
    assert_eq!(file.matches("\"build\":7").count(), 1, "{file}");
    assert!(!file.contains("\"build\":8"), "{file}");
    goes_on_with(&mut rt, &model, "\"build\":7").await;
}

/// The wake record is lost (its write reported success but it never
/// landed) and the first read-back read fails. The retry reads the file
/// and shows the wait not woken, so the wake is refused as unwritten and
/// the turn still waits. Without the retry the unreadable first attempt
/// would take the write as truth and wake on a record that is not there.
#[tokio::test]
async fn a_wake_whose_record_is_lost_and_read_back_fails_once_is_refused() {
    let mut fs = fills();
    fs.loses = Some(r#""wait":"event""#);
    fs.fail_reads_after = Some((r#""wait":"event""#, 1));
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("never"));
    let mut rt = over(fs, &model).await;
    turn_that_waits(&mut rt).await;

    let woke = rt.wake("go", json!({"build": 7})).await;
    assert!(matches!(woke, Err(WakeError::Record(_))), "{woke:?}");
    assert!(
        rt.waiting().is_some_and(|w| !w.woken),
        "it still waits: the write was taken as truth on one failed read"
    );
}

/// Reading the wake back keeps failing (every attempt). Memory takes the
/// written record as the truth and the turn wakes, where before it
/// reported the end unwritten while the file already showed it, and a
/// second end followed.
#[tokio::test]
async fn a_wait_whose_read_back_keeps_failing_ends_on_the_written_record() {
    let mut fs = fills();
    // Once the wake record lands, every read fails: the sync before the
    // write still passes, each read-back attempt fails, and memory notes
    // the write. (The event path, not human_turn: its resume reads would
    // fail too while the failures last.)
    fs.fail_reads_after = Some((r#""wait":"event""#, 1000));
    let fail_reads = fs.fail_reads.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("read it"));
    let mut rt = over(fs, &model).await;
    turn_that_waits(&mut rt).await;

    rt.wake("go", json!({"build": 7})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    let again = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(again, Err(WakeError::Woken)), "{again:?}");

    fail_reads.store(0, Ordering::SeqCst);
    goes_on_with(&mut rt, &model, "\"build\":7").await;
}

/// Reverse: the wake append reports failure after the whole record
/// landed (only its newline lost). The file shows the wake, so it is
/// taken: no second wake record, the turn goes on.
#[tokio::test]
async fn a_wake_whose_append_failed_after_landing_still_wakes() {
    let fs = fills();
    let misfires = fs.misfires.clone();
    let mem = fs.fs.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let mut rt = over(fs, &model).await;
    turn_that_waits(&mut rt).await;

    misfires.store(true, Ordering::SeqCst);
    rt.wake("go", json!({"build": 7})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    let again = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(again, Err(WakeError::Woken)), "{again:?}");
    let file = file_text(&mem, rt.hooks().store().path()).await;
    assert_eq!(file.matches("\"build\":7").count(), 1, "{file}");
    assert!(!file.contains("\"build\":8"), "{file}");
    goes_on_with(&mut rt, &model, "\"build\":7").await;
}

/// The wake's sync read cannot read the file, so whether an earlier wake
/// is already there is unknown: the wake is refused as unknown
/// (`WakeError::Unknown`) and nothing is written. Once reads work, the
/// same wake is written once and the turn goes on with it.
#[tokio::test]
async fn a_wake_whose_sync_cannot_read_is_refused_as_unknown_and_writes_nothing() {
    let fs = fills();
    let fail_reads = fs.fail_reads.clone();
    let mem = fs.fs.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let mut rt = over(fs, &model).await;
    turn_that_waits(&mut rt).await;
    let path = rt.hooks().store().path().to_path_buf();

    fail_reads.store(usize::MAX, Ordering::SeqCst);
    let woke = rt.wake("go", json!({"build": 7})).await;
    assert!(matches!(woke, Err(WakeError::Unknown)), "{woke:?}");
    assert!(rt.waiting().is_some_and(|w| !w.woken), "still waiting");
    let file = file_text(&mem, &path).await;
    assert!(!file.contains("\"build\":7"), "{file}");

    fail_reads.store(0, Ordering::SeqCst);
    rt.wake("go", json!({"build": 8})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    let file = file_text(&mem, &path).await;
    assert!(!file.contains("\"build\":7"), "{file}");
    assert_eq!(file.matches("\"build\":8").count(), 1, "{file}");
    goes_on_with(&mut rt, &model, "\"build\":8").await;
}

/// A wake record is already in the file while memory still waits
/// (another writer landed it). The wake's sync finds it: no write is
/// attempted, the answer is the state (`Woken`), not a disk failure, and
/// the turn goes on with the earlier record.
#[tokio::test]
async fn an_earlier_wake_in_the_file_is_found_by_the_sync_and_answered_woken() {
    let fs = fills();
    let mem = fs.fs.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let mut rt = over(fs, &model).await;
    turn_that_waits(&mut rt).await;
    assert!(rt.waiting().is_some_and(|w| !w.woken));
    let path = plant_earlier_wake(&rt, &mem).await;

    let woke = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(woke, Err(WakeError::Woken)), "{woke:?}");
    assert!(
        rt.waiting().is_some_and(|w| w.woken),
        "synced from the file"
    );
    let file = file_text(&mem, &path).await;
    assert_eq!(file.matches("\"build\":7").count(), 1, "{file}");
    assert!(!file.contains("\"build\":8"), "{file}");
    goes_on_with(&mut rt, &model, "\"build\":7").await;
}

/// An earlier wake is in the file and the sync read fails once: whether
/// the earlier wake is there is unknown, so nothing is written (a blind
/// write would leave two wake records). Once reads work, the sync finds
/// the earlier wake and answers `Woken`.
#[tokio::test]
async fn a_wake_whose_sync_fails_writes_no_second_record_over_an_earlier_wake() {
    let fs = fills();
    let fail_reads = fs.fail_reads.clone();
    let mem = fs.fs.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let mut rt = over(fs, &model).await;
    turn_that_waits(&mut rt).await;
    let path = plant_earlier_wake(&rt, &mem).await;

    fail_reads.store(1, Ordering::SeqCst);
    let woke = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(woke, Err(WakeError::Unknown)), "{woke:?}");
    assert!(
        rt.waiting().is_some_and(|w| !w.woken),
        "memory unchanged: the sync never read"
    );
    let again = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(again, Err(WakeError::Woken)), "{again:?}");
    let file = file_text(&mem, &path).await;
    assert_eq!(file.matches("\"build\":7").count(), 1, "{file}");
    assert!(!file.contains("\"build\":8"), "{file}");
}

/// The arming read at the waiting turn's end fails, so memory holds no
/// waiting run while the file does. A wake reloads from the file: a wrong
/// event is refused there and writes nothing, the right one wakes, and
/// the turn goes on with it.
#[tokio::test]
async fn a_wake_reloads_a_waiting_run_the_failed_arm_left_only_in_the_file() {
    let mut fs = fills();
    // The one read after the waiting record lands (the arming read)
    // fails: the turn waits in the file only.
    fs.fail_reads_after = Some((r#""wait":"waiting""#, 1));
    let mem = fs.fs.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let mut rt = over(fs, &model).await;
    turn_that_waits(&mut rt).await;
    assert!(rt.waiting().is_none(), "memory holds nothing");

    let wrong = rt.wake("stop", json!({"build": 9})).await;
    assert!(
        matches!(wrong, Err(WakeError::OtherEvent { .. })),
        "{wrong:?}"
    );
    rt.wake("go", json!({"build": 7})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    let file = file_text(&mem, rt.hooks().store().path()).await;
    assert_eq!(file.matches("\"build\":7").count(), 1, "{file}");
    assert!(!file.contains("\"build\":9"), "{file}");
    goes_on_with(&mut rt, &model, "\"build\":7").await;
}
