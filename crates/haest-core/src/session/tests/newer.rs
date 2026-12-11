//! A session file a newer haest wrote, with words and kinds of part this
//! haest does not know.

use serde_json::json;

use super::*;
use crate::{
    messages::{StopReason, ToolChange, ToolChangeMessage, ToolResultMessage, UserMessage},
    provider::ToolSpec,
    run::{last_session_run, replay_run},
    task_board::TaskStatus,
    testing::{text_answer, tool_answer},
};

/// A `message` record holding `message`, with its message changed by `edit`.
fn message_line(message: Message, edit: impl FnOnce(&mut Value)) -> String {
    let mut message = serde_json::to_value(message).unwrap();
    edit(&mut message);
    json!({"type": "message", "t": 1, "message": message}).to_string()
}

/// The `message` record of `message` as it is.
fn line(message: Message) -> String {
    message_line(message, |_| {})
}

/// The answer to call `id`.
fn result(id: &str) -> Message {
    Message::Tool(ToolResultMessage {
        tool_call_id: id.into(),
        tool_name: "Read".into(),
        content: "text".into(),
        is_error: false,
        media: Vec::new(),
    })
}

/// `part` put first in the `content` of an answer's JSON.
fn with_part(part: Value) -> impl FnOnce(&mut Value) {
    move |answer| answer["content"].as_array_mut().unwrap().insert(0, part)
}

/// A part of an answer that a newer haest added is left out and the answer
/// kept, with its calls and their results: the whole answer was lost on
/// resume, and the results of its calls with it.
#[test]
fn an_answer_keeps_what_this_haest_knows_of_it() {
    let answer = tool_answer(&[("c1", "Read", json!({"path": "a"}))]);
    let file = [
        line(Message::user("read a")),
        message_line(
            Message::Assistant(answer.clone()),
            with_part(json!({"type": "citation", "url": "https://example.com/"})),
        ),
        line(result("c1")),
    ]
    .join("\n");
    let s = replay(&file);
    assert_eq!(s.corrupt_lines, 0);
    assert_eq!(
        s.messages,
        [
            Message::user("read a"),
            Message::Assistant(answer),
            result("c1")
        ]
    );
}

/// A part a newer haest added that a result answers (a call of a kind this
/// haest does not know) goes with its result: no provider is sent a result
/// without its call, and the calls this haest knows keep theirs. The
/// result is dropped as one whose call was lost is, by where it stands, and
/// counted with them.
#[test]
fn a_result_whose_call_was_left_out_goes_with_it() {
    let answer = tool_answer(&[("c1", "Read", json!({"path": "a"}))]);
    let lines = [
        line(Message::user("read a")),
        message_line(
            Message::Assistant(answer.clone()),
            with_part(json!({"type": "hosted_call", "id": "h1", "name": "Fetch"})),
        ),
        line(result("h1")),
        line(result("c1")),
    ];
    let s = replay(&lines.join("\n"));
    let kept = [
        Message::user("read a"),
        Message::Assistant(answer),
        result("c1"),
    ];
    assert_eq!((&s.messages[..], s.corrupt_lines), (&kept[..], 1));
    for messages in replayed_everywhere(&lines) {
        assert_eq!(messages, kept);
    }
}

/// What `lines` replay as: a session's messages, a durable run's read
/// alone, and the same run's read from a session file.
fn replayed_everywhere(lines: &[String]) -> [Vec<Message>; 3] {
    let run = r#"{"type":"run","t":1,"key":"job-1","inputHash":"0f","base":0}"#;
    let log = [&[run.to_string()][..], lines].concat().join("\n");
    [
        replay(&lines.join("\n")).messages,
        replay_run(&log).unwrap().messages,
        last_session_run(&log).unwrap().messages,
    ]
}

/// A newer haest's call and a later call of this haest's may share an id:
/// providers number calls per answer (`call_0`). The later call's result is
/// kept: it was left out as the newer call's, and the call that ran was
/// answered as interrupted.
#[test]
fn a_call_that_shares_an_id_with_a_newer_haests_keeps_its_result() {
    let fetched = message_line(
        Message::Assistant(text_answer("fetching")),
        with_part(json!({"type": "hosted_call", "id": "call_0", "name": "Fetch"})),
    );
    let read = tool_answer(&[("call_0", "Read", json!({"path": "a"}))]);
    let lines = [
        line(Message::user("fetch it")),
        fetched,
        line(result("call_0")),
        line(Message::user("read a")),
        line(Message::Assistant(read.clone())),
        line(result("call_0")),
    ];
    let kept = [
        Message::user("fetch it"),
        Message::Assistant(text_answer("fetching")),
        Message::user("read a"),
        Message::Assistant(read),
        result("call_0"),
    ];
    for messages in replayed_everywhere(&lines) {
        assert_eq!(messages, kept);
    }
}

/// A part a newer haest added that names a call of the same answer by its
/// id leaves that call's result in place: it was left out as the part's,
/// and the call that ran was answered as interrupted.
#[test]
fn a_newer_part_that_names_a_known_call_leaves_its_result() {
    let answer = tool_answer(&[("toolu_1", "Read", json!({"path": "a"}))]);
    let lines = [
        line(Message::user("read a")),
        message_line(
            Message::Assistant(answer.clone()),
            with_part(json!({"type": "call_note", "id": "toolu_1"})),
        ),
        line(result("toolu_1")),
    ];
    let kept = [
        Message::user("read a"),
        Message::Assistant(answer),
        result("toolu_1"),
    ];
    for messages in replayed_everywhere(&lines) {
        assert_eq!(messages, kept);
    }
}

/// A message of a role a newer haest added is left out, as a record of a
/// kind haest does not know is: it was counted as a corrupt line, and a
/// host told the human of a torn line.
#[test]
fn a_message_of_a_role_this_haest_does_not_know_is_left_out() {
    let verdict = json!({"role": "verdict", "content": "a newer haest's"});
    let file = [
        line(Message::user("hi")),
        json!({"type": "message", "t": 1, "message": verdict}).to_string(),
        line(Message::Assistant(text_answer("hello"))),
    ];
    let s = replay(&file.join("\n"));
    let kept = [
        Message::user("hi"),
        Message::Assistant(text_answer("hello")),
    ];
    assert_eq!((&s.messages[..], s.corrupt_lines), (&kept[..], 0));
}

/// A tool change a newer haest added is left out, and the rest of its
/// message kept: the whole message was lost, and with it the baseline, so a
/// resumed conversation sent another `tools` array than the one its later
/// changes were made on.
#[test]
fn a_tool_change_keeps_what_this_haest_knows_of_it() {
    let tool = |name: &str| ToolSpec {
        name: name.into(),
        description: "d".into(),
        parameters: json!({"type": "object"}),
    };
    let change = Message::ToolChange(ToolChangeMessage {
        changes: vec![
            ToolChange::Removed {
                name: "Clock".into(),
            },
            ToolChange::Added {
                tool: tool("Lookup"),
            },
        ],
        baseline: Some(vec![tool("Clock")]),
    });
    let renamed = json!({"type": "renamed", "from": "Clock", "to": "Time"});
    let file = [
        line(Message::user("hi")),
        message_line(change.clone(), |m| {
            m["changes"].as_array_mut().unwrap().insert(1, renamed);
        }),
        line(Message::Assistant(text_answer("ok"))),
    ]
    .join("\n");
    let s = replay(&file);
    assert_eq!(s.corrupt_lines, 0);
    assert_eq!(
        s.messages,
        [
            Message::user("hi"),
            change,
            Message::Assistant(text_answer("ok"))
        ]
    );
}

/// A part or a change with no `type`, or one of a known type that does not
/// read, still makes its record corrupt: only a type this haest does not
/// know is a newer haest's. A call's part, a variant that holds a struct of
/// its own, is no exception.
#[test]
fn a_part_with_no_type_or_a_broken_one_is_still_refused() {
    let answer = Message::Assistant(text_answer("hello"));
    let file = [
        message_line(answer.clone(), with_part(json!({"text": "no type"}))),
        message_line(answer.clone(), with_part(json!({"type": "text"}))),
        message_line(answer, with_part(json!({"type": "tool_call"}))),
        message_line(
            Message::ToolChange(ToolChangeMessage {
                changes: Vec::new(),
                baseline: None,
            }),
            |m| m["changes"] = json!([{"type": "removed"}]),
        ),
    ]
    .join("\n");
    let s = replay(&file);
    assert_eq!((s.messages.len(), s.corrupt_lines), (0, 4));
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
        nudge: None,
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
