//! An edit the API rejects (a 400): the history from before it comes back,
//! or the conversation would fail the same way at every call after.

use haest_core::{
    LoopEvent, Message,
    session::replay,
    testing::{text_answer, tool_answer},
};
use serde_json::json;

use super::{haest_notes, on_disk, on_disk_with, rejected, users, write_command};
use crate::{BuildOptions, Resume};

/// Regression: the history came back only at the process's next model
/// call, so in `-p` (the process ends with the turn) a resume sent the
/// rejected edit again, and every call after failed the same way.
#[tokio::test]
async fn a_resume_after_the_turn_the_api_refused_sends_the_history_from_before_the_edit() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rt, model, file) = on_disk(dir.path()).await;
    let command = write_command(&file, &users(&["the task, shortened"]));
    model.push(tool_answer(&[(
        "call-1",
        "Bash",
        json!({ "command": command }),
    )]));
    model.push(rejected("messages.0: a bad edit"));
    let first = rt.human_turn("the task", &mut |_: LoopEvent| {}).await;
    assert!(first.error.is_some(), "{first:?}");
    let id = rt.session_id();
    drop(rt);

    let resume = BuildOptions {
        resume: Resume::Id(id),
        ..BuildOptions::default()
    };
    let (mut rt, model, _) = on_disk_with(dir.path(), |i| i, resume).await;
    model.push(text_answer("done"));
    let second = rt.human_turn("go on", &mut |_: LoopEvent| {}).await;
    assert_eq!(second.error, None, "{second:?}");

    let sent = &model.requests()[0].messages;
    assert_eq!(
        sent[0],
        Message::user("the task"),
        "the history before the edit"
    );
    let said = haest_notes(sent);
    assert!(
        said.iter().any(|n| n.contains("messages.0: a bad edit")),
        "the model is told why: {said:?}"
    );
}

/// Regression: the history put back was taken for the model's own edit,
/// so the call after it skipped the compaction a full window needs.
#[tokio::test]
async fn the_history_put_back_is_compacted_when_it_fills_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rt, model, file) = on_disk(dir.path()).await;
    let command = write_command(&file, &users(&["the task, shortened"]));
    let mut full = tool_answer(&[("call-1", "Bash", json!({ "command": command }))]);
    full.usage.input = 1_000_000;
    model.push(full);
    model.push(rejected("messages.0: a bad edit"));
    model.push(text_answer("the summary"));
    model.push(text_answer("done"));

    let first = rt.human_turn("the task", &mut |_: LoopEvent| {}).await;
    assert!(first.error.is_some(), "{first:?}");
    assert!(
        rt.ui().compactions().is_empty(),
        "the edit itself is never summarised"
    );
    let second = rt.human_turn("go on", &mut |_: LoopEvent| {}).await;
    assert_eq!(second.error, None, "{second:?}");
    assert_eq!(
        rt.ui().compactions().len(),
        1,
        "{:?}",
        rt.ui().compactions()
    );
    assert_eq!(model.requests().len(), 4, "the summary's call and main's");
}

#[tokio::test]
async fn an_edit_the_api_rejects_gives_back_the_history_from_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rt, model, file) = on_disk(dir.path()).await;
    let command = write_command(&file, &users(&["the task, shortened"]));
    model.push(tool_answer(&[(
        "call-1",
        "Bash",
        json!({ "command": command }),
    )]));
    model.push(rejected("messages.0: a bad edit"));
    model.push(text_answer("done"));

    let first = rt.human_turn("the task", &mut |_: LoopEvent| {}).await;
    assert!(first.error.is_some(), "{first:?}");
    assert_eq!(
        model.requests()[1].messages[0],
        Message::user("the task, shortened"),
        "the edit went out"
    );
    let second = rt.human_turn("go on", &mut |_: LoopEvent| {}).await;
    assert_eq!(second.error, None, "{second:?}");

    let sent = &model.requests()[2].messages;
    assert_eq!(
        sent[0],
        Message::user("the task"),
        "the history before the edit"
    );
    let said = haest_notes(sent);
    assert!(
        said.iter().any(|n| n.contains("messages.0: a bad edit")),
        "the model is told why: {said:?}"
    );
    assert_eq!(super::held(&file), *sent, "the file holds it too");
    rt.hooks().flush().await;
    let session = (dir.path().join("data/sessions")).join(format!("{}.jsonl", rt.session_id()));
    let back = replay(&std::fs::read_to_string(session).unwrap());
    assert_eq!(back.messages, rt.agent().history(), "a resume has it");
    assert_eq!(
        rt.ui().infos().len(),
        2,
        "the human is told of the edit and the rejection"
    );
}
