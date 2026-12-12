//! A wake whose write and the session file read back after it disagree
//! for a while: a read back that fails once or for good, a record lost,
//! an append that reports failure after it landed, and a write refused
//! with the file unreadable. The file is the truth, and a wake is never
//! written twice.

use std::sync::atomic::{AtomicBool, Ordering};

use super::{
    fills::{Fills, file_text, goes_on_with, one_wake, waiting_on_go},
    *,
};

/// A disk with room that misbehaves only as the test arms it.
fn fills() -> Fills {
    Fills::new(&Arc::new(AtomicBool::new(false)))
}

/// Reads a wake's read-back makes before memory takes the write as the
/// truth: haest-durable's own count, which a test arms to exhaust exactly.
const READ_BACK_ATTEMPTS: usize = 3;

/// The wake record lands but the first read-back read fails. The retry
/// reads it, the turn wakes, and no second wake record is written (a
/// second wake is refused as already woken). The failure is armed when
/// the wake record lands, so the sync before the write still passes.
#[tokio::test]
async fn a_wake_whose_read_back_fails_once_still_wakes() {
    let mut fs = fills();
    fs.fail_reads_after = Some((r#""wait":"event""#, 1));
    let (mut rt, model, mem) = waiting_on_go(fs).await;

    rt.wake("go", json!({"build": 7})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    let again = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(again, Err(WakeError::Woken)), "{again:?}");
    one_wake(&rt, &mem, 7).await;
    goes_on_with(&mut rt, &model, 7).await;
}

/// The wake record is lost (its write reported success but it never
/// landed) and the first read-back read fails. The retry reads the file
/// and shows the wait not woken, so the wake is refused and the turn
/// still waits. Without the retry the unreadable first attempt would
/// take the write as truth and wake on a record that is not there.
#[tokio::test]
async fn a_wake_whose_record_is_lost_and_read_back_fails_once_is_refused() {
    let mut fs = fills();
    fs.loses = Some(r#""wait":"event""#);
    fs.fail_reads_after = Some((r#""wait":"event""#, 1));
    let (mut rt, _model, _mem) = waiting_on_go(fs).await;

    let woke = rt.wake("go", json!({"build": 7})).await;
    assert!(matches!(woke, Err(WakeError::Record(_))), "{woke:?}");
    assert!(rt.waiting().is_some_and(|w| !w.woken), "it still waits");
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
    // the write.
    fs.fail_reads_after = Some((r#""wait":"event""#, 1000));
    let fail_reads = fs.fail_reads.clone();
    let (mut rt, model, _mem) = waiting_on_go(fs).await;

    rt.wake("go", json!({"build": 7})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    let again = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(again, Err(WakeError::Woken)), "{again:?}");

    fail_reads.store(0, Ordering::SeqCst);
    goes_on_with(&mut rt, &model, 7).await;
}

/// The human types over a turn that waits, and every read-back of the
/// wait's end fails. The input runs: the turn goes on and reads it, and
/// the file holds the one end. Before, the turn was said to still wait
/// on an end the file held, and the next input wrote a second one.
#[tokio::test]
async fn typed_input_whose_read_back_keeps_failing_runs_and_ends_the_wait_once() {
    let mut fs = fills();
    fs.fail_reads_after = Some((r#""wait":"message""#, READ_BACK_ATTEMPTS));
    let (mut rt, model, mem) = waiting_on_go(fs).await;

    let end = rt.human_turn("typed", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
    assert!(!end.input_unread, "{end:?}");
    assert_eq!(model.requests().len(), 2, "the input was read");
    let file = file_text(&rt, &mem).await;
    assert_eq!(file.matches(r#""wait":"message""#).count(), 1, "{file}");
}

/// Reverse: the wake append reports failure after the whole record
/// landed (only its newline lost). The file shows the wake, so it is
/// taken: no second wake record, the turn goes on.
#[tokio::test]
async fn a_wake_whose_append_failed_after_landing_still_wakes() {
    let fs = fills();
    let misfires = fs.misfires.clone();
    let (mut rt, model, mem) = waiting_on_go(fs).await;

    misfires.store(true, Ordering::SeqCst);
    rt.wake("go", json!({"build": 7})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    let again = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(again, Err(WakeError::Woken)), "{again:?}");
    one_wake(&rt, &mem, 7).await;
    goes_on_with(&mut rt, &model, 7).await;
}

/// The wake's write is refused (a full disk) and the file cannot be read
/// after it: whether it landed is unknown (`WakeError::Unknown`), and the
/// turn still waits. Once the disk has room and reads, the same event is
/// taken once.
#[tokio::test]
async fn a_refused_write_the_file_cannot_check_is_unknown() {
    let full = Arc::new(AtomicBool::new(false));
    let mut fs = Fills::new(&full);
    // Each wake append arms failures for every read-back attempt, so the
    // second wake below wakes on its write (the file unreadable) too.
    fs.fail_reads_after = Some((r#""wait":"event""#, READ_BACK_ATTEMPTS));
    let (mut rt, model, mem) = waiting_on_go(fs).await;

    full.store(true, Ordering::SeqCst);
    let woke = rt.wake("go", json!({"build": 7})).await;
    assert!(matches!(woke, Err(WakeError::Unknown)), "{woke:?}");
    assert!(rt.waiting().is_some_and(|w| !w.woken), "it still waits");

    full.store(false, Ordering::SeqCst);
    rt.wake("go", json!({"build": 8})).await.unwrap();
    one_wake(&rt, &mem, 8).await;
    goes_on_with(&mut rt, &model, 8).await;
}

/// The human types over a turn that waits, the wait's end is refused (a
/// full disk), and the file cannot be read after: whether it landed is
/// unknown, so the input comes back unread with no model call, and the
/// turn still waits.
#[tokio::test]
async fn typed_input_over_a_refused_write_the_file_cannot_check_comes_back_unread() {
    let full = Arc::new(AtomicBool::new(false));
    let mut fs = Fills::new(&full);
    fs.fail_reads_after = Some((r#""wait":"message""#, READ_BACK_ATTEMPTS));
    let (mut rt, model, mem) = waiting_on_go(fs).await;

    full.store(true, Ordering::SeqCst);
    let end = rt.human_turn("typed", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::Error, "{end:?}");
    assert!(end.input_unread, "{end:?}");
    assert!(rt.waiting().is_some_and(|w| !w.woken), "it still waits");
    assert_eq!(model.requests().len(), 1, "no model call");
    let file = file_text(&rt, &mem).await;
    assert!(!file.contains(r#""wait":"message""#), "{file}");
}
