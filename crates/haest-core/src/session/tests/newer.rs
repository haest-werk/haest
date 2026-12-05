//! A session file a newer haest wrote, with words this haest does not know.

use super::*;
use crate::{
    messages::{StopReason, UserMessage},
    run::replay_run,
    task_board::TaskStatus,
    testing::text_answer,
};

/// A `message` record holding `message`, with its message changed by `edit`.
fn message_line(message: Message, edit: impl FnOnce(&mut Value)) -> String {
    let mut message = serde_json::to_value(message).unwrap();
    edit(&mut message);
    serde_json::json!({"type": "message", "t": 1, "message": message}).to_string()
}

/// A word a newer haest adds never makes its record corrupt, so no message,
/// model change or task list is lost on resume: an answer's stop reason reads
/// as `error`, a media part of an unknown kind is left out, an effort
/// unchanged (the model change in the same record kept), a task's status
/// kept as written.
#[test]
fn a_newer_haests_words_replay() {
    let user = Message::User(UserMessage {
        content: "hi".into(),
        media: Vec::new(),
    });
    let file = [
        message_line(user, |m| {
            m["media"] = serde_json::json!([
                {"kind": "hologram", "mediaType": "x/holo", "data": "AA==", "name": "h"}
            ]);
        }),
        message_line(Message::Assistant(text_answer("hello")), |m| {
            m["stopReason"] = "paused".into();
        }),
        r#"{"type":"config","t":3,"model":"openrouter:m2","effort":"ultra"}"#.into(),
        r#"{"type":"tasks","t":4,"tasks":[{"id":"1","subject":"s","status":"blocked","updatedAt":4}]}"#.into(),
    ]
    .join("\n");
    let s = replay(&file);
    assert_eq!(s.corrupt_lines, 0);
    let [Message::User(user), Message::Assistant(answer)] = &s.messages[..] else {
        panic!("a user message and an answer expected: {:?}", s.messages)
    };
    assert_eq!((user.content.as_str(), user.media.len()), ("hi", 0));
    assert_eq!(
        (answer.text(), answer.stop_reason),
        ("hello".into(), StopReason::Error)
    );
    assert_eq!(s.model_spec.as_deref(), Some("openrouter:m2"));
    assert_eq!(s.effort, EffortChange::Unchanged);
    let tasks = s.tasks.unwrap();
    let blocked = &tasks[0].status;
    assert!(matches!(blocked, TaskStatus::Unknown(w) if w.as_str() == "blocked"));
}

/// A durable run's `run_end` with a stop reason a newer haest added still
/// ends the run: a second start returns it, and nothing runs again.
#[test]
fn a_run_end_a_newer_haest_wrote_still_ends_the_run() {
    let log = [
        r#"{"type":"run","t":1,"key":"job-1","inputHash":"0f","base":0}"#,
        r#"{"type":"run_end","t":2,"key":"job-1","stopReason":"paused","text":"hello"}"#,
    ]
    .join("\n");
    let run = replay_run(&log).unwrap();
    assert_eq!(run.corrupt_lines, 0);
    let end = run.end.expect("the run ended");
    assert_eq!(
        (end.stop_reason, end.text.as_str()),
        (StopReason::Error, "hello")
    );
}
