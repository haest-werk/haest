//! Taking the model's edit of its history file: what an edit makes of the
//! history, every edit that is refused, its media, a read and a write that
//! fail, and the wait on an edit the API may reject (rejected.rs).

mod rejected;

use haest_core::{
    AgentDeps, AgentOptions, MediaPart, SharedDeps, ShutWorkspace, ToolResultMessage, Tools,
    UserMessage,
    fs::ShutFs,
    messages::MediaKind,
    testing::{ScriptedProvider, tool_answer},
};
use haest_settings::Settings;
use serde_json::{Value, json};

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
    let bytes = file_bytes(&history[..len]);
    let written = Written {
        hash: hash_of(&bytes),
        len,
        size: bytes.len(),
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

/// `state` judging `bytes` against `history`.
fn judged(
    state: &mut FileState,
    bytes: &[u8],
    history: &[Message],
) -> Option<Result<Taken, String>> {
    state.judge(Ok(bytes), history)
}

#[test]
fn a_file_as_haest_wrote_it_changes_nothing() {
    let history = history();
    let mut state = written_from(&history, 2);
    assert_eq!(
        judged(&mut state, &file_bytes(&history[..2]), &history),
        None
    );
}

#[test]
fn nothing_is_taken_before_haest_wrote_the_file() {
    let mut state = FileState::default();
    let bytes = edit(&[Message::user("x")]);
    assert_eq!(judged(&mut state, &bytes, &history()), None);
}

#[test]
fn an_edit_becomes_the_history_with_the_step_after_it() {
    let history = history();
    let mut state = written_from(&history, 2);
    let taken = judged(&mut state, &edit(&[Message::user("the task")]), &history);
    let want = vec![Message::user("the task"), call("A"), result("A")];
    assert_eq!(
        taken,
        Some(Ok(Taken {
            history: want,
            from: 2,
            to: 1
        }))
    );
    assert_eq!(state.written.map(|w| w.len), Some(1));
}

#[test]
fn an_edit_that_is_not_json_is_refused_and_judged_once() {
    let history = history();
    let mut state = written_from(&history, 2);
    let broken = br#"{"messages": [{"role": "user", "content": "the ta"#;
    assert!(matches!(judged(&mut state, broken, &history), Some(Err(_))));
    // The same bytes again (the write after it failed): not judged twice.
    assert_eq!(judged(&mut state, broken, &history), None);
    // Another edit is news.
    let other = br#"{"items": []}"#;
    assert!(matches!(judged(&mut state, other, &history), Some(Err(_))));
}

/// Regression: one hash stood for both what haest wrote and what it last
/// judged, so after a refused edit and a write that failed, every edit was
/// refused as one of a history since replaced.
#[test]
fn after_a_refused_edit_and_a_failed_write_the_next_edit_is_taken() {
    let history = history();
    let mut state = written_from(&history, 2);
    assert!(matches!(
        judged(&mut state, b"not json", &history),
        Some(Err(_))
    ));
    let taken = judged(&mut state, &edit(&[Message::user("x")]), &history);
    assert!(matches!(taken, Some(Ok(_))), "{taken:?}");
}

/// A file that could not be read (a link, too big) is refused once for
/// one reason.
#[test]
fn a_file_that_cannot_be_read_is_refused_once_per_reason() {
    let history = history();
    let mut state = written_from(&history, 2);
    let link = state.judge(Err("it is a symbolic link"), &history);
    assert_eq!(link, Some(Err("it is a symbolic link".into())));
    assert_eq!(state.judge(Err("it is a symbolic link"), &history), None);
    assert!(state.judge(Err("it is over 8 bytes"), &history).is_some());
}

#[test]
fn an_edit_no_provider_takes_is_refused() {
    let history = history();
    // A result whose call the model cut.
    let mut state = written_from(&history, 2);
    let orphan = edit(&[Message::user("the task"), result("B")]);
    assert!(matches!(
        judged(&mut state, &orphan, &history),
        Some(Err(_))
    ));
    // A call whose result the model cut, before the step's own.
    let mut state = written_from(&history, 2);
    let open = edit(&[Message::user("the task"), call("B")]);
    assert!(matches!(judged(&mut state, &open, &history), Some(Err(_))));
}

/// A compaction replaced the history after the file was written: what the
/// edit started from is gone.
#[test]
fn an_edit_of_a_history_since_replaced_is_refused() {
    let history = history();
    let mut state = written_from(&history, 2);
    let compacted = [
        Message::user("summary"),
        Message::user("a long aside"),
        call("A"),
        result("A"),
    ];
    let bytes = edit(&[Message::user("y")]);
    assert!(matches!(
        judged(&mut state, &bytes, &compacted),
        Some(Err(_))
    ));
}

fn picture(data: &str) -> Message {
    Message::User(UserMessage {
        content: "look".into(),
        media: vec![MediaPart {
            kind: MediaKind::Image,
            media_type: "image/png".into(),
            data: data.into(),
            name: "shot.png".into(),
        }],
        nudge: None,
    })
}

/// The file holds a placeholder, never the bytes; an edit that keeps it
/// keeps the image, one that drops the part drops it, and one that names
/// media haest does not hold is refused.
#[test]
fn media_is_a_placeholder_in_the_file_and_comes_back_when_kept() {
    let data = "AAAA".repeat(1000);
    let history = vec![
        picture(&data),
        Message::user("an aside"),
        call("A"),
        result("A"),
    ];
    let written = String::from_utf8(file_bytes(&history[..2])).unwrap();
    assert!(!written.contains(&data), "no base64 in the file");
    let held: Value = serde_json::from_str(&written).unwrap();
    let shown = held["messages"][0]["media"][0]["data"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(shown.contains("3000"), "its size: {shown}");

    let mut kept: Vec<Value> = held["messages"].as_array().unwrap()[..1].to_vec();
    let mut state = written_from(&history, 2);
    let bytes = serde_json::to_vec(&json!({ "messages": kept })).unwrap();
    let Some(Ok(taken)) = judged(&mut state, &bytes, &history) else {
        panic!("taken")
    };
    assert_eq!(taken.history[0], history[0], "the image is back");

    let mut state = written_from(&history, 2);
    let bytes = edit(&[Message::user("look")]);
    let Some(Ok(taken)) = judged(&mut state, &bytes, &history) else {
        panic!("taken")
    };
    assert_eq!(
        taken.history[0],
        Message::user("look"),
        "dropped with its part"
    );

    // A placeholder of nothing held, and bytes the model wrote in itself:
    // a session file holds only media a message brought.
    for data in ["<media 0000000000000000, 9 bytes, kept by haest>", "BBBB"] {
        kept[0]["media"][0]["data"] = json!(data);
        let mut state = written_from(&history, 2);
        let bytes = serde_json::to_vec(&json!({ "messages": kept })).unwrap();
        let judged = judged(&mut state, &bytes, &history);
        assert!(
            matches!(&judged, Some(Err(why)) if why.contains("shot.png")),
            "{data}: {judged:?}"
        );
    }
}

/// A file over the cap is refused, saying so; one gone is no edit.
#[tokio::test]
async fn a_file_over_the_cap_is_refused_and_one_gone_is_nothing() {
    let fs = haest_core::fs::MemFs::from_files([("/s/history.json", "0123456789")]);
    let file = HistoryFile::new(Path::new("/s"), fs.into());
    assert_eq!(file.read(10).await, Some(Ok(b"0123456789".to_vec())));
    assert!(matches!(file.read(9).await, Some(Err(why)) if why.contains('9')));
    let gone = HistoryFile::new(Path::new("/elsewhere"), haest_core::fs::MemFs::new().into());
    assert_eq!(gone.read(10).await, None);
}

/// Regression: a kill between a write and its rename left its new file
/// behind for good. The first write sweeps them; nothing else goes.
#[tokio::test]
async fn the_first_write_sweeps_what_a_killed_one_left() {
    use haest_core::fs::Fs as _;
    let fs = haest_core::fs::MemFs::from_files([
        ("/s/.history.json.0123abcd", "half"),
        ("/s/notes.txt", "kept"),
    ]);
    let file = HistoryFile::new(Path::new("/s"), fs.clone().into());
    file.write(b"one").await.unwrap();
    let entries = fs.read_dir(Path::new("/s")).await.unwrap();
    let mut names: Vec<String> = entries.into_iter().map(|e| e.name).collect();
    names.sort();
    assert_eq!(names, ["history.json", "notes.txt"]);
    assert_eq!(fs.read(Path::new("/s/history.json")).await.unwrap(), b"one");
}

#[test]
fn the_prompt_says_where_the_file_is() {
    let note = prompt_note(Path::new("/data/spill/s1/history.json"));
    assert!(note.contains("/data/spill/s1/history.json"), "{note}");
}

/// A write that fails is told to the human once, however often it fails.
#[tokio::test]
async fn a_failed_write_is_told_once() {
    let settings = Settings {
        history_file: true,
        ..crate::testkit::settings()
    };
    let (hooks, ui) = crate::testkit::hooks_on(settings, ShutFs);
    let model = ScriptedProvider::new([]);
    let shared = SharedDeps::new(model.resolver(), "/w", ShutWorkspace);
    let deps = AgentDeps::new(shared, Tools::new(), "");
    let history = vec![Message::user("the task")];
    let agent = Agent::new(deps, AgentOptions::new("scripted:m").with_history(history));
    hooks.write_history(&agent).await;
    hooks.write_history(&agent).await;
    assert_eq!(ui.warnings().len(), 1, "{:?}", ui.warnings());
}
