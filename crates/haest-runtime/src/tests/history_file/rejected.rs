//! An edit the API rejects (a 400): the history from before it comes back,
//! or the conversation would fail the same way at every call after.

use haest_core::{
    LoopEvent, Message,
    session::replay,
    testing::{text_answer, tool_answer},
};
use serde_json::json;

use super::{haest_notes, on_disk, rejected, users, write_command};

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
