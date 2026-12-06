//! Taking the model's edit of its history file: what an edit makes of the
//! history, and every edit that is refused.

use haest_core::{ToolResultMessage, testing::tool_answer};
use serde_json::json;

use super::*;

fn result(id: &str) -> Message {
    Message::Tool(ToolResultMessage {
        tool_call_id: id.into(),
        tool_name: "Bash".into(),
        content: "ok".into(),
        is_error: false,
        media: Vec::new(),
    })
}

fn call(id: &str) -> Message {
    Message::Assistant(tool_answer(&[(id, "Bash", json!({"command": "true"}))]))
}

/// The file as haest wrote it from `history`'s first `len` messages.
fn written_from(history: &[Message], len: usize) -> FileState {
    let written = Written {
        hash: hash_of(&file_bytes(&history[..len])),
        len,
    };
    FileState {
        written: Some(written),
        ..FileState::default()
    }
}

/// The file the model wrote: `{"messages": [...]}` of `messages`.
fn edit(messages: &[Message]) -> Vec<u8> {
    serde_json::to_vec(&json!({ "messages": messages })).unwrap()
}

/// Written before the step's answer and its result: those are the tail.
fn history() -> Vec<Message> {
    vec![
        Message::user("the task"),
        Message::user("a long aside"),
        call("A"),
        result("A"),
    ]
}

#[test]
fn a_file_as_haest_wrote_it_changes_nothing() {
    let history = history();
    let mut state = written_from(&history, 2);
    assert_eq!(state.adopt(&file_bytes(&history[..2]), &history), None);
    assert!(state.notes.is_empty());
}

#[test]
fn nothing_is_taken_before_haest_wrote_the_file() {
    let mut state = FileState::default();
    assert_eq!(state.adopt(&edit(&[Message::user("x")]), &history()), None);
    assert!(state.notes.is_empty());
}

#[test]
fn an_edit_becomes_the_history_with_the_step_after_it() {
    let history = history();
    let mut state = written_from(&history, 2);
    let taken = state.adopt(&edit(&[Message::user("the task")]), &history);
    assert_eq!(
        taken,
        Some(vec![Message::user("the task"), call("A"), result("A")])
    );
    assert_eq!(state.notes.len(), 1, "the model is told");
    assert_eq!(state.written.map(|w| w.len), Some(1));
}

#[test]
fn an_edit_that_is_not_json_is_refused_and_said_once() {
    let history = history();
    let mut state = written_from(&history, 2);
    let broken = br#"{"messages": [{"role": "user", "content": "the ta"#;
    assert_eq!(state.adopt(broken, &history), None);
    assert_eq!(state.notes.len(), 1, "the model is told why");
    // The same bytes again (the write after it failed): not said twice.
    assert_eq!(state.adopt(broken, &history), None);
    assert_eq!(state.notes.len(), 1);
    // Another edit is news.
    assert_eq!(state.adopt(br#"{"items": []}"#, &history), None);
    assert_eq!(state.notes.len(), 2);
}

#[test]
fn an_edit_no_provider_takes_is_refused() {
    let history = history();
    // A result whose call the model cut.
    let mut state = written_from(&history, 2);
    let orphan = edit(&[Message::user("the task"), result("B")]);
    assert_eq!(state.adopt(&orphan, &history), None);
    assert_eq!(state.notes.len(), 1);
    // A call whose result the model cut, before the step's own.
    let mut state = written_from(&history, 2);
    let open = edit(&[Message::user("the task"), call("B")]);
    assert_eq!(state.adopt(&open, &history), None);
    assert_eq!(state.notes.len(), 1);
}

/// A /clear, a rewind or a compaction replaced the history after the file
/// was written: what the edit started from is gone.
#[test]
fn an_edit_of_a_history_since_replaced_is_refused() {
    let history = history();
    let mut state = written_from(&history, 2);
    let cleared = [Message::user("new")];
    assert_eq!(state.adopt(&edit(&[Message::user("x")]), &cleared), None);
    let compacted = [
        Message::user("summary"),
        Message::user("a long aside"),
        call("A"),
        result("A"),
    ];
    assert_eq!(state.adopt(&edit(&[Message::user("y")]), &compacted), None);
    assert_eq!(state.notes.len(), 2);
}

#[test]
fn the_prompt_says_where_the_file_is_and_that_the_meter_comes() {
    let path = Path::new("/data/spill/s1/history.json");
    assert_eq!(prompt_note(None, false), None);
    let both = prompt_note(Some(path), true).unwrap();
    assert!(both.contains("/data/spill/s1/history.json"));
    let meter = prompt_note(None, true).unwrap();
    assert!(!meter.contains("history.json"));
}
