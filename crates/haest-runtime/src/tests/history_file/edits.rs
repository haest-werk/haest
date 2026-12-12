//! A Bash call that rewrites the history file mid-turn is what the next
//! model call sends, the step's answer and result after it and the meter
//! after them, and the session file rebuilds that history.

use haest_core::{
    LoopEvent, Message,
    session::replay,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use haest_settings::{BuiltinTools, Settings};
use serde_json::json;

use super::{haest_notes, on_disk, on_disk_with, users, write_command};
use crate::{
    BuildOptions, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

#[tokio::test]
async fn a_bash_edit_of_the_history_file_is_what_the_next_model_call_sends() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rt, model, file) = on_disk(dir.path()).await;
    let command = write_command(&file, &users(&["the task, shortened"]));
    model.push(tool_answer(&[(
        "call-1",
        "Bash",
        json!({ "command": command }),
    )]));
    model.push(text_answer("done"));

    let outcome = rt.human_turn("the task", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    let asked = model.requests();
    assert_eq!(asked.len(), 2);
    let named = file.display().to_string();
    assert!(
        asked[0].system.contains(&named),
        "the prompt names the file"
    );
    let sent = &asked[1].messages;
    assert_eq!(sent.len(), 4, "{sent:?}");
    assert_eq!(sent[0], Message::user("the task, shortened"));
    assert!(matches!(&sent[1], Message::Assistant(a) if a.tool_calls().count() == 1));
    assert!(matches!(&sent[2], Message::Tool(r) if r.tool_call_id == "call-1"));
    // The step's note last: what became of the edit, then the meter, whose
    // first number is the step's.
    let said = haest_notes(sent);
    assert_eq!(said.len(), 1, "{sent:?}");
    assert!(matches!(&sent[3], Message::User(u) if u.content == said[0]));
    let lines: Vec<&str> = said[0].lines().collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(first_number(lines[1]), Some(1), "{}", lines[1]);

    // The file holds what the second call sent, and the session file
    // rebuilds the history the conversation has.
    assert_eq!(super::held(&file), *sent);
    rt.hooks().flush().await;
    let session = (dir.path().join("data/sessions")).join(format!("{}.jsonl", rt.session_id()));
    let back = replay(&std::fs::read_to_string(session).unwrap());
    assert_eq!(back.messages, rt.agent().history());
    assert_eq!(
        back.messages.len(),
        5,
        "the edit, the step, its note, the answer"
    );
    assert_eq!(rt.ui().warnings(), Vec::<String>::new());
    assert_eq!(rt.ui().infos().len(), 1, "the human is told of the edit");
}

/// An image's bytes are in the session file once, in the result that read
/// it: an edit that keeps the image is recorded with its placeholder, and a
/// resume of the file has the image back.
#[tokio::test]
async fn an_edit_that_keeps_an_image_records_its_placeholder_and_replays_its_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("shot.png");
    std::fs::write(&shot, vec![7u8; 3000]).unwrap();
    let read_too = |mut inputs: RuntimeInputs| {
        inputs.settings.tools.read = true;
        inputs
    };
    let (mut rt, model, file) = on_disk_with(dir.path(), read_too, BuildOptions::default()).await;
    model.push(tool_answer(&[(
        "call-1",
        "Read",
        json!({ "file_path": shot }),
    )]));
    let shorten = format!(
        r#"sed -i.bak 's/"the task"/"the task, shortened"/' '{}'"#,
        file.display()
    );
    model.push(tool_answer(&[(
        "call-2",
        "Bash",
        json!({ "command": shorten }),
    )]));
    model.push(text_answer("done"));

    let outcome = rt.human_turn("the task", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    assert_eq!(
        model.requests()[2].messages[0],
        Message::user("the task, shortened")
    );
    let history = rt.agent().history();
    let Some(Message::Tool(read)) = history.get(2) else {
        panic!("the Read's result: {history:?}")
    };
    let data = &read.media.first().expect("the image").data;
    assert_eq!(data.len(), 4000, "the edit kept the image's bytes");

    rt.hooks().flush().await;
    let session = (dir.path().join("data/sessions")).join(format!("{}.jsonl", rt.session_id()));
    let text = std::fs::read_to_string(session).unwrap();
    assert_eq!(text.matches(data.as_str()).count(), 1, "the bytes once");
    let edit = (text.lines())
        .find(|l| l.contains(r#""type":"history""#))
        .expect("the edit's record");
    assert!(edit.contains("<media "), "{edit}");
    let back = replay(&text);
    assert_eq!(back.corrupt_lines, 0);
    assert_eq!(back.messages, rt.agent().history());
}

/// The first whole number in `text`.
fn first_number(text: &str) -> Option<u64> {
    (text.split(|c: char| !c.is_ascii_digit()))
        .find(|w| !w.is_empty())
        .and_then(|w| w.parse().ok())
}

/// Off (the default), no file is written and the model reads no note.
#[tokio::test]
async fn without_the_settings_there_is_no_file_and_no_note() {
    let model = ScriptedProvider::new([
        tool_answer(&[("call-1", "Read", json!({ "path": "/w/a.txt" }))]),
        text_answer("done"),
    ]);
    let settings = Settings {
        tools: BuiltinTools {
            read: true,
            ..BuiltinTools::NONE
        },
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    };
    let fs = haest_core::fs::MemFs::from_files([("/w/a.txt", "hi")]);
    let inputs = RuntimeInputs::new(settings, World::files(fs))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    assert_eq!(rt.hooks().history_path(), None);
    let outcome = rt.human_turn("read it", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    let sent = &model.requests()[1].messages;
    assert!(matches!(sent.last(), Some(Message::Tool(_))), "{sent:?}");
}
