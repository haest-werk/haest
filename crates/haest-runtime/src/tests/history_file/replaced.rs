//! The host replaced the history (a /clear, a rewind) after haest wrote the
//! file: what the file held belongs to the history that is gone, so an edit
//! of it is no edit of the new one, and the model hears nothing of it.

use haest_core::{
    LoopEvent, Message,
    testing::{text_answer, tool_answer},
};
use serde_json::json;

use super::{haest_notes, on_disk, users};

/// One step that runs a tool, then the end of the turn.
fn a_step_then_done(model: &haest_core::testing::ScriptedProvider) {
    model.push(tool_answer(&[(
        "call-9",
        "Bash",
        json!({"command": "true"}),
    )]));
    model.push(text_answer("done"));
}

/// The last request's messages, which must be `history` and the step after
/// it, the meter's line the only thing haest said.
fn sent_after(model: &haest_core::testing::ScriptedProvider, history: &[Message]) -> Vec<Message> {
    let sent = model.requests().last().unwrap().messages.clone();
    assert_eq!(sent[..history.len()], *history, "{sent:?}");
    let said = haest_notes(&sent);
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].lines().count(), 1, "the meter only: {said:?}");
    sent
}

#[tokio::test]
async fn after_a_clear_an_edit_of_the_old_conversation_is_not_taken() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rt, model, file) = on_disk(dir.path()).await;
    model.push(text_answer("one"));
    let old = rt.human_turn("the old task", &mut |_: LoopEvent| {}).await;
    assert_eq!(old.error, None, "{old:?}");
    std::fs::write(&file, users(&["edited before the clear"]).to_string()).unwrap();

    rt.clear().await.unwrap();
    a_step_then_done(&model);
    let outcome = rt.human_turn("a new task", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    let sent = sent_after(&model, &[Message::user("a new task")]);
    assert_eq!(super::held(&file), sent);
    assert_eq!(rt.ui().infos(), Vec::<String>::new());
}

#[tokio::test]
async fn after_a_rewind_an_edit_of_the_cut_conversation_is_not_taken() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rt, model, file) = on_disk(dir.path()).await;
    model.push(text_answer("one"));
    model.push(text_answer("two"));
    for text in ["first", "second"] {
        let outcome = rt.human_turn(text, &mut |_: LoopEvent| {}).await;
        assert_eq!(outcome.error, None, "{outcome:?}");
    }
    std::fs::write(&file, users(&["edited before the rewind"]).to_string()).unwrap();

    // Messages 1 and 2 are the first turn's: the second is cut.
    let session = rt.session_id();
    assert_eq!(rt.rewind(&session, 2).await.unwrap(), 2);
    a_step_then_done(&model);
    let outcome = rt.human_turn("third", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    let kept = rt.agent().history()[..3].to_vec();
    assert_eq!(kept[2], Message::user("third"));
    let sent = sent_after(&model, &kept);
    assert_eq!(super::held(&file), sent);
    assert_eq!(rt.ui().infos(), Vec::<String>::new());
}
