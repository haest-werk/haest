//! The model's history file in whole conversations (`history_file` and
//! `meter` on), on the disk: an edit taken (edits.rs), a file swapped for a
//! link (links.rs), an edit the API rejects (rejected.rs), a /clear and a
//! rewind (replaced.rs), a mod's change and a resume (mods.rs), and a
//! subagent, which never touches it (subagents.rs).

mod edits;
mod links;
mod mods;
mod rejected;
mod replaced;
mod subagents;

use std::path::{Path, PathBuf};

use haest_core::{
    AssistantMessage, ChildEnv, ErrorKind, Message, StopReason, WorkspaceMode,
    testing::ScriptedProvider,
};
use haest_settings::{BuiltinTools, Settings};
use serde_json::{Value, json};

use crate::{
    BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// A runtime on the disk under `dir` (Bash, no approvals, the history
/// file and the meter on) whose model answers from the script it returns,
/// and its history file.
async fn on_disk(dir: &Path) -> (Runtime<Recorded>, ScriptedProvider, PathBuf) {
    on_disk_with(dir, |inputs| inputs, BuildOptions::default()).await
}

/// [`on_disk`] with `more` made of its inputs, built with `opts`.
async fn on_disk_with(
    dir: &Path,
    more: impl FnOnce(RuntimeInputs) -> RuntimeInputs,
    opts: BuildOptions,
) -> (Runtime<Recorded>, ScriptedProvider, PathBuf) {
    let settings = Settings {
        workspace: WorkspaceMode::Real,
        tools: BuiltinTools {
            bash: true,
            ..BuiltinTools::NONE
        },
        approvals: false,
        history_file: true,
        meter: true,
        data_dir: dir.join("data"),
        ..Settings::bare(dir, dir)
    };
    let path = std::env::var("PATH").unwrap_or_default();
    let world = World::disk(ChildEnv::new([("PATH", path)]));
    let model = ScriptedProvider::new([]);
    let inputs = more(RuntimeInputs::new(settings, world).with_models(model.resolver()));
    let rt = build(inputs, Recorded::default(), Deny, opts)
        .await
        .unwrap();
    let file = rt.hooks().history_path().unwrap().to_path_buf();
    (rt, model, file)
}

/// A Bash command that makes `file` hold `json`.
fn write_command(file: &Path, json: &Value) -> String {
    format!("printf '%s' '{json}' > '{}'", file.display())
}

/// `{"messages": [...]}` of user messages with these texts.
fn users(texts: &[&str]) -> Value {
    let messages: Vec<Value> = (texts.iter())
        .map(|t| json!({"role": "user", "content": t}))
        .collect();
    json!({ "messages": messages })
}

/// The messages the history file holds now.
fn held(file: &Path) -> Vec<Message> {
    let held: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    serde_json::from_value(held["messages"].clone()).unwrap()
}

/// A call the API refused as malformed (a 400), saying `why`.
fn rejected(why: &str) -> AssistantMessage {
    let mut m = AssistantMessage::start("scripted", "m");
    m.stop_reason = StopReason::Error;
    m.error_kind = Some(ErrorKind::InvalidRequest);
    m.error_message = Some(why.into());
    m
}

/// The text of each user message in `messages` that haest wrote.
fn haest_notes(messages: &[Message]) -> Vec<&str> {
    (messages.iter())
        .filter_map(|m| match m {
            Message::User(u) if u.content.starts_with("[haest]") => Some(u.content.as_str()),
            _ => None,
        })
        .collect()
}
