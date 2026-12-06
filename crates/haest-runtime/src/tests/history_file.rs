//! The model's history file in a whole conversation (`history_file` and
//! `meter` on): a Bash call that rewrites it mid-turn is what the next
//! model call sends, the step's answer and result after it and the meter
//! after them, and the session file rebuilds that history.

use haest_core::{
    ChildEnv, LoopEvent, Message, WorkspaceMode,
    session::replay,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use haest_settings::{BuiltinTools, Settings};
use serde_json::json;

use crate::{
    BuildOptions, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

#[tokio::test]
async fn a_bash_edit_of_the_history_file_is_what_the_next_model_call_sends() {
    let dir = tempfile::tempdir().unwrap();
    let settings = Settings {
        workspace: WorkspaceMode::Real,
        tools: BuiltinTools {
            bash: true,
            ..BuiltinTools::NONE
        },
        approvals: false,
        history_file: true,
        meter: true,
        data_dir: dir.path().join("data"),
        ..Settings::bare(dir.path(), dir.path())
    };
    let path = std::env::var("PATH").unwrap_or_default();
    let world = World::disk(ChildEnv::new([("PATH", path)]));
    let model = ScriptedProvider::new([]);
    let inputs = RuntimeInputs::new(settings, world).with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    let file = rt.hooks().history_path().unwrap().to_path_buf();
    let shortened = json!({"messages": [{"role": "user", "content": "the task, shortened"}]});
    let command = format!("printf '%s' '{shortened}' > '{}'", file.display());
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
    let Message::User(after) = &sent[3] else {
        panic!("the step's note last: {sent:?}")
    };
    assert!(
        after.content.contains("[haest] step 1"),
        "{}",
        after.content
    );

    // The file holds what the second call sent, and the session file
    // rebuilds the history the conversation has.
    let held: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let held: Vec<Message> = serde_json::from_value(held["messages"].clone()).unwrap();
    assert_eq!(held, *sent);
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
    let inputs = RuntimeInputs::new(settings, World::files(fs)).with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    assert_eq!(rt.hooks().history_path(), None);
    let outcome = rt.human_turn("read it", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    let sent = &model.requests()[1].messages;
    assert!(matches!(sent.last(), Some(Message::Tool(_))), "{sent:?}");
}
