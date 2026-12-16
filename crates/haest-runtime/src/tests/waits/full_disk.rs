//! A wait's event sent while the disk is full: the event did not land, so
//! the wake is refused and the turn still waits for it.

use std::sync::atomic::{AtomicBool, Ordering};

use super::{
    fills::{Fills, over},
    *,
};

#[tokio::test]
async fn an_event_that_could_not_be_written_is_refused_and_the_turn_still_waits() {
    let full = Arc::new(AtomicBool::new(false));
    let fs = Fills::new(&full);
    let model = waits(json!({"event": "go", "reason": "the go"}));
    model.push(text_answer("went"));
    let mut rt = over(fs, &model).await;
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
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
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
    let mut rt = over(fs, &model).await;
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
    let mut rt = over(fs, &model).await;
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
    let mut rt = over(fs, &model).await;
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
    let rt = over(fs, &model).await;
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
