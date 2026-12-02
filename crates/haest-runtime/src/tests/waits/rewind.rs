//! A rewind while a durable turn waits: a resume goes on with that turn,
//! so nothing is cut from under it until a turn of the human's ends it.

use haest_core::{
    fs::Fs,
    session::{RewindError, replay},
};

use super::*;

/// The session file `rt` writes.
async fn file_text(fs: &MemFs, rt: &Runtime<Recorded>) -> String {
    rt.hooks().flush().await;
    let path = format!("/data/sessions/{}.jsonl", rt.session_id());
    fs.read_to_string(std::path::Path::new(&path))
        .await
        .unwrap()
}

#[tokio::test]
async fn a_rewind_while_a_turn_waits_is_refused_until_a_turn_ends_it() {
    let fs = Arc::new(MemFs::new());
    let model = ScriptedProvider::new([
        tool_answer(&[("w1", "Wait", json!({"seconds": 3600, "reason": "an hour"}))]),
        text_answer("ok, not waiting"),
    ]);
    let mut rt = built(&fs, durable(), &model, Resume::New).await;
    turn_that_waits(&mut rt).await;
    let history = rt.agent().history().to_vec();
    let before = file_text(&fs, &rt).await;

    let refused = rt.rewind(&rt.session_id(), 1).await;
    assert!(matches!(refused, Err(RewindError::TurnOpen)), "{refused:?}");
    assert_eq!(rt.agent().history(), history.as_slice());
    assert_eq!(file_text(&fs, &rt).await, before, "nothing written");
    assert!(rt.waiting().is_some(), "it still waits");

    let end = rt.human_turn("never mind", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert_eq!(rt.rewind(&rt.session_id(), 1).await.unwrap(), 1);
    let saved = replay(&file_text(&fs, &rt).await);
    assert_eq!(saved.messages.len(), 1, "{:?}", saved.messages);
}
