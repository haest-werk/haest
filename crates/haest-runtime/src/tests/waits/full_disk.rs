//! A wait's event sent while the disk is full: the event did not land, so
//! the wake is refused and the turn still waits for it.

use std::{
    io,
    path::Path,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use async_trait::async_trait;
use haest_core::fs::{DirEntry, Fs, FsStat};

use super::*;

/// A disk that fills up: while `full`, nothing more is written.
struct Fills {
    fs: Arc<MemFs>,
    full: Arc<AtomicBool>,
    /// It fills once a record holding all of these was appended (each on
    /// its own: a record's keys come in either order).
    fills_after: &'static [&'static str],
    /// A record holding this is lost, though its append says it was
    /// written.
    loses: Option<&'static str>,
    /// Reads still forced to fail, one per read (T91): armed by a
    /// test after its turn waits, so only the reads that follow pay.
    fail_reads: Arc<AtomicUsize>,
    /// The next append lands whole but reports failure (its newline
    /// stripped): the record is in the file anyway (T91, reverse).
    misfires: Arc<AtomicBool>,
    /// After an append holding this marker lands, this many reads
    /// fail (T91): stages "sync passed, read-back fails" and "the
    /// arming read after a waiting turn fails".
    fail_reads_after: Option<(&'static str, usize)>,
}

impl Fills {
    fn new(full: &Arc<AtomicBool>) -> Self {
        Self {
            fs: Arc::new(MemFs::new()),
            full: full.clone(),
            fills_after: &[],
            loses: None,
            fail_reads: Arc::new(AtomicUsize::new(0)),
            misfires: Arc::new(AtomicBool::new(false)),
            fail_reads_after: None,
        }
    }

    fn check(&self) -> io::Result<()> {
        if self.full.load(Ordering::SeqCst) {
            return Err(io::Error::other("No space left on device"));
        }
        Ok(())
    }
}

#[async_trait]
impl Fs for Fills {
    async fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        if self.fail_reads.load(Ordering::SeqCst) > 0 {
            self.fail_reads.fetch_sub(1, Ordering::SeqCst);
            return Err(io::Error::other("read failed (injected)"));
        }
        self.fs.read(path).await
    }
    async fn stat(&self, path: &Path) -> io::Result<FsStat> {
        self.fs.stat(path).await
    }
    async fn read_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>> {
        self.fs.read_dir(path).await
    }
    async fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.check()?;
        self.fs.write(path, data).await
    }
    async fn append(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.check()?;
        let record = String::from_utf8_lossy(data);
        if let Some((marker, reads)) = self.fail_reads_after
            && record.contains(marker)
        {
            self.fail_reads.store(reads, Ordering::SeqCst);
        }
        if self.loses.is_some_and(|text| record.contains(text)) {
            return Ok(());
        }
        if self.misfires.swap(false, Ordering::SeqCst) {
            let landed = data.strip_suffix(b"\n").unwrap_or(data);
            self.fs.append(path, landed).await?;
            return Err(io::Error::other("append failed after landing (injected)"));
        }
        self.fs.append(path, data).await?;
        let fills = &self.fills_after;
        if !fills.is_empty() && fills.iter().all(|text| record.contains(text)) {
            self.full.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
    async fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.fs.create_dir(path).await
    }
    async fn remove(&self, path: &Path) -> io::Result<()> {
        self.fs.remove(path).await
    }
    async fn remove_all(&self, path: &Path) -> io::Result<()> {
        self.fs.remove_all(path).await
    }
    async fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.fs.rename(from, to).await
    }
}

#[tokio::test]
async fn an_event_that_could_not_be_written_is_refused_and_the_turn_still_waits() {
    let full = Arc::new(AtomicBool::new(false));
    let fs = Fills::new(&full);
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let inputs = RuntimeInputs::new(durable(), World::files(fs))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    turn_that_waits(&mut rt).await;

    full.store(true, Ordering::SeqCst);
    let woke = rt.wake("go", json!({"build": 7})).await;
    assert!(matches!(woke, Err(WakeError::Record(_))), "{woke:?}");
    assert!(rt.waiting().is_some_and(|w| !w.woken), "it still waits");
    assert_eq!(rt.next_agent_turn(), None, "nothing goes on");

    // The disk has room again: the same event, sent again, is taken.
    full.store(false, Ordering::SeqCst);
    rt.wake("go", json!({"build": 8})).await.unwrap();
    let input = rt.next_agent_turn().expect("goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert!(wait_result(&model.requests()[1]).contains("\"build\":8"));
}

/// Round 5 N1, round 4 C1(a), with no session: the human types over a turn
/// that waits for an event while the disk is full. The wait's end cannot
/// be written, so the turn ends `Error` with the input unread, still
/// waiting (not woken), and no model call; why starts as the human was
/// told, for a peer that sees only the end. It went on with the wait
/// unrecorded and answered its Wait call "waiting".
#[tokio::test]
async fn a_wait_whose_end_cannot_be_written_ends_in_error_still_waiting() {
    let full = Arc::new(AtomicBool::new(false));
    let fs = Fills::new(&full);
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("never"));
    let inputs = RuntimeInputs::new(durable(), World::files(fs))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    turn_that_waits(&mut rt).await;
    let asked = model.requests().len();

    full.store(true, Ordering::SeqCst);
    let end = rt
        .human_turn("never mind the go", &mut |_: LoopEvent| {})
        .await;
    assert_eq!(end.stop_reason, StopReason::Error, "{end:?}");
    assert!(end.input_unread, "{end:?}");
    let why = end.error.as_deref().unwrap_or_default();
    assert!(
        why.starts_with("The input did not run:"),
        "a peer sees it: {why}"
    );
    assert!(rt.waiting().is_some_and(|w| !w.woken), "it still waits");
    assert_eq!(model.requests().len(), asked, "no model call");
}

/// Round 5 N6: a woken turn goes on and waits again, and the disk fills as
/// that wait is recorded, so the human's input cannot end it. The new wait
/// is told: the turn ends still waiting on it. "Waiting" was held back for
/// the input to end that wait, and never said.
#[tokio::test]
async fn a_new_wait_the_input_could_not_end_is_told() {
    let full = Arc::new(AtomicBool::new(false));
    let mut fs = Fills::new(&full);
    fs.fills_after = &[r#""again""#, r#""wait":"waiting""#];
    let model = waits(json!({"event": "go", "reason": "the go"}));
    let again = json!({"event": "again", "reason": "the next"});
    model.push(tool_answer(&[("w2", "Wait", again)]));
    let inputs = RuntimeInputs::new(durable(), World::files(fs))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    turn_that_waits(&mut rt).await;
    rt.wake("go", json!({})).await.unwrap();

    let end = rt.human_turn("typed", &mut |_: LoopEvent| {}).await;
    rt.hooks().flush().await;
    assert_eq!(end.stop_reason, StopReason::Error, "{end:?}");
    assert!(end.input_unread, "{end:?}");
    let waits_for = rt.waiting().and_then(|w| w.event.clone());
    assert_eq!(waits_for.as_deref(), Some("again"));
    let said = rt.ui().infos();
    let told = said
        .iter()
        .any(|l| l.starts_with("Waiting") && l.contains("again"));
    assert!(told, "the new wait is told: {said:?}");
}

/// Round 5 N8: the human types over a turn that waits, and the wait's end
/// is lost though its write said it was written. Read back, the records
/// do not say the wait ended, so it ends nothing, as a write that failed:
/// the turn ends `Error`, still waiting, its input unread, with no model
/// call. It went on with the wait unrecorded, as `wake` would not.
#[tokio::test]
async fn a_wait_whose_end_is_lost_ends_nothing() {
    let full = Arc::new(AtomicBool::new(false));
    let mut fs = Fills::new(&full);
    fs.loses = Some(r#""wait":"message""#);
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("never"));
    let inputs = RuntimeInputs::new(durable(), World::files(fs))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    turn_that_waits(&mut rt).await;
    let asked = model.requests().len();

    let end = rt
        .human_turn("never mind the go", &mut |_: LoopEvent| {})
        .await;
    assert_eq!(end.stop_reason, StopReason::Error, "{end:?}");
    assert!(end.input_unread, "{end:?}");
    assert!(rt.waiting().is_some_and(|w| !w.woken), "it still waits");
    assert_eq!(model.requests().len(), asked, "no model call");
}

/// Round 4 C1: a turn waits for an event, the disk fills up, and the human
/// types over a session: the wait's end cannot be written. The turn ends
/// without reading the input, still waiting, and the person's input comes
/// back unread (`Unread`) with no model call; the session is idle again.
/// It went on with the wait unrecorded, its Wait call answered "waiting",
/// the input left unread with no stop, and the session ran it again as the
/// person's turn, which found the wait not due and did it all again,
/// forever. Once the disk has room, the same input ends the wait and is read.
#[cfg(feature = "session")]
#[tokio::test]
async fn over_a_session_a_wait_whose_end_cannot_be_written_gives_the_input_back() {
    use haest_session::{Hub, Input, SessionError, start};

    let full = Arc::new(AtomicBool::new(false));
    let fs = Fills::new(&full);
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("read it"));
    let inputs = RuntimeInputs::new(durable(), World::files(fs))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    let rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    let session = start(rt, Hub::new("s"));
    let end = session.turn(Input::human("wait for go")).await.unwrap();
    assert_eq!(end.stop_reason, StopReason::Waiting);

    full.store(true, Ordering::SeqCst);
    let typed = session.turn(Input::human("never mind the go"));
    let back = tokio::time::timeout(Duration::from_secs(10), typed)
        .await
        .expect("the turn ends, the session does not loop");
    assert!(matches!(back, Err(SessionError::Unreadable)), "{back:?}");
    assert_eq!(model.requests().len(), 1, "no model call");
    let waits = session.with(|rt| Box::pin(async move { rt.waiting().is_some() }));
    assert!(waits.await.unwrap(), "the turn still waits");
    tokio::time::timeout(Duration::from_secs(10), session.settled())
        .await
        .expect("the session settles");

    full.store(false, Ordering::SeqCst);
    let end = session
        .turn(Input::human("never mind the go"))
        .await
        .unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
    assert_eq!(model.requests().len(), 2, "the input was read");
    session.close().await;
}

/// T91: the wake record lands but the first read-back read fails.
/// The retry reads it, the turn wakes, and no second wake record is
/// written (a second wake is refused as already woken). The
/// failure is armed when the wake record lands, so the sync before
/// the write still passes and read-back attempt 1 takes it.
#[tokio::test]
async fn a_wake_whose_read_back_fails_once_still_wakes() {
    let full = Arc::new(AtomicBool::new(false));
    let mut fs = Fills::new(&full);
    fs.fail_reads_after = Some((r#""wait":"event""#, 1));
    let mem = fs.fs.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let inputs = RuntimeInputs::new(durable(), World::files(fs)).with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    turn_that_waits(&mut rt).await;

    rt.wake("go", json!({"build": 7})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    let again = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(again, Err(WakeError::Woken)), "{again:?}");
    // And the file holds exactly the one wake record.
    let path = rt.hooks().store().path().to_path_buf();
    let file = String::from_utf8_lossy(&mem.read(&path).await.unwrap()).into_owned();
    assert_eq!(file.matches("\"build\":7").count(), 1, "{file}");
    assert!(!file.contains("\"build\":8"), "{file}");

    let input = rt.next_agent_turn().expect("goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert!(wait_result(&model.requests()[1]).contains("\"build\":7"));
}

/// T91: the wake record is lost (its write reported success but it
/// never landed) and the first read-back read fails. The retry
/// reads the file and shows the wait not woken, so the wake is
/// refused as unwritten and the turn still waits. Without the
/// retry the unreadable first attempt would take the write as
/// truth and wake on a record that is not there.
#[tokio::test]
async fn a_wake_whose_record_is_lost_and_read_back_fails_once_is_refused() {
    let full = Arc::new(AtomicBool::new(false));
    let mut fs = Fills::new(&full);
    fs.loses = Some(r#""wait":"event""#);
    fs.fail_reads_after = Some((r#""wait":"event""#, 1));
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("never"));
    let inputs = RuntimeInputs::new(durable(), World::files(fs)).with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    turn_that_waits(&mut rt).await;

    let woke = rt.wake("go", json!({"build": 7})).await;
    assert!(matches!(woke, Err(WakeError::Record(_))), "{woke:?}");
    assert!(
        rt.waiting().is_some_and(|w| !w.woken),
        "it still waits: the write was taken as truth on one failed read"
    );
}

/// T91: reading the wake back keeps failing (every attempt).
/// Memory takes the written record as the truth and the turn wakes,
/// where before it reported the end unwritten while the file
/// already showed it, and a second end followed.
#[tokio::test]
async fn a_wait_whose_read_back_keeps_failing_ends_on_the_written_record() {
    let full = Arc::new(AtomicBool::new(false));
    let mut fs = Fills::new(&full);
    // Once the wake record lands, every read fails: the sync before
    // the write still passes, each read-back attempt fails, and
    // memory notes the write. (The event path, not human_turn: its
    // resume reads would fail too while the failures last.)
    fs.fail_reads_after = Some((r#""wait":"event""#, 1000));
    let fail_reads = fs.fail_reads.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("read it"));
    let inputs = RuntimeInputs::new(durable(), World::files(fs)).with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    turn_that_waits(&mut rt).await;

    rt.wake("go", json!({"build": 7})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    let again = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(again, Err(WakeError::Woken)), "{again:?}");

    fail_reads.store(0, Ordering::SeqCst);
    let input = rt.next_agent_turn().expect("goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert!(wait_result(&model.requests()[1]).contains("\"build\":7"));
}

/// T91 reverse: the wake append reports failure after the whole
/// record landed (only its newline lost). The file shows the wake,
/// so it is taken: no second wake record, the turn goes on.
#[tokio::test]
async fn a_wake_whose_append_failed_after_landing_still_wakes() {
    let full = Arc::new(AtomicBool::new(false));
    let fs = Fills::new(&full);
    let misfires = fs.misfires.clone();
    let mem = fs.fs.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let inputs = RuntimeInputs::new(durable(), World::files(fs)).with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    turn_that_waits(&mut rt).await;

    misfires.store(true, Ordering::SeqCst);
    rt.wake("go", json!({"build": 7})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    let again = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(again, Err(WakeError::Woken)), "{again:?}");
    let path = rt.hooks().store().path().to_path_buf();
    let file = String::from_utf8_lossy(&mem.read(&path).await.unwrap()).into_owned();
    assert_eq!(file.matches("\"build\":7").count(), 1, "{file}");
    assert!(!file.contains("\"build\":8"), "{file}");

    let input = rt.next_agent_turn().expect("goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert!(wait_result(&model.requests()[1]).contains("\"build\":7"));
}

/// T91: the wake's sync read cannot read the file, so whether an
/// earlier wake is already there is unknown: the wake is refused
/// as unknown (`WakeError::Unknown`) and nothing is written. Once
/// reads work, the same wake is written once and the turn goes on
/// with it.
#[tokio::test]
async fn a_wake_whose_sync_cannot_read_is_refused_as_unknown_and_writes_nothing() {
    let full = Arc::new(AtomicBool::new(false));
    let fs = Fills::new(&full);
    let fail_reads = fs.fail_reads.clone();
    let mem = fs.fs.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let inputs = RuntimeInputs::new(durable(), World::files(fs)).with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    turn_that_waits(&mut rt).await;

    fail_reads.store(usize::MAX, Ordering::SeqCst);
    let woke = rt.wake("go", json!({"build": 7})).await;
    assert!(matches!(woke, Err(WakeError::Unknown)), "{woke:?}");
    assert!(rt.waiting().is_some_and(|w| !w.woken), "still waiting");
    let path = rt.hooks().store().path().to_path_buf();
    let file = String::from_utf8_lossy(&mem.read(&path).await.unwrap()).into_owned();
    assert!(!file.contains("\"build\":7"), "{file}");
    assert!(!file.contains("\"build\":8"), "{file}");

    fail_reads.store(0, Ordering::SeqCst);
    rt.wake("go", json!({"build": 8})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");
    let file = String::from_utf8_lossy(&mem.read(&path).await.unwrap()).into_owned();
    assert!(!file.contains("\"build\":7"), "{file}");
    assert_eq!(file.matches("\"build\":8").count(), 1, "{file}");

    let input = rt.next_agent_turn().expect("goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert!(wait_result(&model.requests()[1]).contains("\"build\":8"));
}

/// T91: a wake record is already in the file while memory still
/// waits (another writer landed it). The wake's sync finds it: no
/// write is attempted, the answer is `Woken`, and the turn goes on
/// with the earlier record.
#[tokio::test]
async fn an_earlier_wake_in_the_file_is_found_by_the_sync_and_answered_woken() {
    let full = Arc::new(AtomicBool::new(false));
    let fs = Fills::new(&full);
    let mem = fs.fs.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let inputs = RuntimeInputs::new(durable(), World::files(fs)).with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    turn_that_waits(&mut rt).await;
    let waiting = rt.waiting().unwrap().clone();
    assert!(!waiting.woken);

    // The earlier wake lands in the file behind memory's back.
    let path = rt.hooks().store().path().to_path_buf();
    let key = waiting
        .run
        .effect_key(&waiting.call_id)
        .as_str()
        .to_string();
    let earlier = format!(
        "{{\"type\":\"tool_state\",\"t\":999,\"key\":\"{key}\",\"callId\":\"{}\",\"state\":{{\"wait\":\"event\",\"event\":\"go\",\"payload\":{{\"build\":7}}}}}}\n",
        waiting.call_id
    );
    mem.append(&path, earlier.as_bytes()).await.unwrap();

    // The sync in the wake finds the earlier record: no write is
    // attempted, and the answer is the state (`Woken`), not a disk
    // failure.
    let woke = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(woke, Err(WakeError::Woken)), "{woke:?}");
    assert!(
        rt.waiting().is_some_and(|w| w.woken),
        "synced from the file"
    );
    let file = String::from_utf8_lossy(&mem.read(&path).await.unwrap()).into_owned();
    assert_eq!(file.matches("\"build\":7").count(), 1, "{file}");
    assert!(!file.contains("\"build\":8"), "{file}");

    let input = rt.next_agent_turn().expect("goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert!(wait_result(&model.requests()[1]).contains("\"build\":7"));
}

/// T91: an earlier wake is in the file and the sync read fails
/// once: whether the earlier wake is there is unknown, so nothing
/// is written (a blind write would leave two wake records). Once
/// reads work, the sync finds the earlier wake and answers `Woken`.
#[tokio::test]
async fn a_wake_whose_sync_fails_writes_no_second_record_over_an_earlier_wake() {
    let full = Arc::new(AtomicBool::new(false));
    let fs = Fills::new(&full);
    let fail_reads = fs.fail_reads.clone();
    let mem = fs.fs.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let inputs = RuntimeInputs::new(durable(), World::files(fs)).with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    turn_that_waits(&mut rt).await;
    let waiting = rt.waiting().unwrap().clone();

    // The earlier wake lands in the file behind memory's back.
    let path = rt.hooks().store().path().to_path_buf();
    let key = waiting
        .run
        .effect_key(&waiting.call_id)
        .as_str()
        .to_string();
    let earlier = format!(
        "{{\"type\":\"tool_state\",\"t\":999,\"key\":\"{key}\",\"callId\":\"{}\",\"state\":{{\"wait\":\"event\",\"event\":\"go\",\"payload\":{{\"build\":7}}}}}}\n",
        waiting.call_id
    );
    mem.append(&path, earlier.as_bytes()).await.unwrap();

    // The wake's sync read takes the one failure.
    fail_reads.store(1, Ordering::SeqCst);
    let woke = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(woke, Err(WakeError::Unknown)), "{woke:?}");
    assert!(
        rt.waiting().is_some_and(|w| !w.woken),
        "memory unchanged: the sync never read"
    );
    let file = String::from_utf8_lossy(&mem.read(&path).await.unwrap()).into_owned();
    assert_eq!(file.matches("\"build\":7").count(), 1, "{file}");
    assert!(!file.contains("\"build\":8"), "{file}");

    let again = rt.wake("go", json!({"build": 8})).await;
    assert!(matches!(again, Err(WakeError::Woken)), "{again:?}");
    let file = String::from_utf8_lossy(&mem.read(&path).await.unwrap()).into_owned();
    assert_eq!(file.matches("\"build\":7").count(), 1, "{file}");
    assert!(!file.contains("\"build\":8"), "{file}");
}

/// T91: the arming read at the waiting turn's end fails, so memory
/// holds no waiting run while the file does. A wake reloads from
/// the file: a wrong event is refused there and writes nothing,
/// the right one wakes, and the turn goes on with it.
#[tokio::test]
async fn a_wake_reloads_a_waiting_run_the_failed_arm_left_only_in_the_file() {
    let full = Arc::new(AtomicBool::new(false));
    let mut fs = Fills::new(&full);
    // The one read after the waiting record lands (the arming read)
    // fails: the turn waits in the file only.
    fs.fail_reads_after = Some((r#""wait":"waiting""#, 1));
    let mem = fs.fs.clone();
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let inputs = RuntimeInputs::new(durable(), World::files(fs)).with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    turn_that_waits(&mut rt).await;
    assert!(rt.waiting().is_none(), "memory holds nothing");

    let wrong = rt.wake("stop", json!({"build": 9})).await;
    assert!(
        matches!(wrong, Err(WakeError::OtherEvent { .. })),
        "{wrong:?}"
    );
    rt.wake("go", json!({"build": 7})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken), "it woke");

    let path = rt.hooks().store().path().to_path_buf();
    let file = String::from_utf8_lossy(&mem.read(&path).await.unwrap()).into_owned();
    assert_eq!(file.matches("\"build\":7").count(), 1, "{file}");
    assert!(!file.contains("\"build\":9"), "{file}");

    let input = rt.next_agent_turn().expect("goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert!(wait_result(&model.requests()[1]).contains("\"build\":7"));
}
