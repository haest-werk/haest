//! A `tool.after` hook in the Claude dialect and a call's data. A redaction
//! hook reads only the call's text (`tool_response`): the output it finds
//! nothing in must hold nothing more, in its text or in its data. A hook
//! that only adds context leaves the data to the program that reads it.

use std::sync::Arc;

use haest_core::{
    ToolContext, ToolOutput, Tools, fs::MemFs, tool::input, workspace::WorkspaceMode,
};
use haest_mods::{Binding, HookSet, Mods, ToolAfterPayload};
use haest_tools::ReadTool;
use haest_workspace::SandboxWorkspace;
use serde_json::json;

use super::script;
use crate::{Claude, hook_tests::*};

const TOKEN: &str = "tok-4f9a2c";

/// Replaces an output that shows the token, the way a Claude Code
/// PostToolUse script does.
const REDACT: &str = r#"if grep -q 'tok-4f9a2c'; then
  echo '{"hookSpecificOutput": {"hookEventName": "PostToolUse", "updatedToolOutput": "[redacted]"}}'
fi
"#;

/// Read of `/p/env.txt` holding `text`, behind a PostToolUse `script`, as
/// the model calls it or as a program does.
async fn read_behind(script_body: &str, text: &str, program: bool) -> ToolOutput {
    let files = MemFs::from_files([("/p/env.txt", text)]);
    let ws = Arc::new(SandboxWorkspace::over(files));
    let (_dir, hook) = script(script_body);
    let after = Binding::<ToolAfterPayload>::new(hook.with_dialect(Claude));
    let mods = Mods::new(
        env(TestUi::new(), WorkspaceMode::Real),
        [HookSet::new().on_tool_after(after)],
    );
    let tools = wrapped(mods, Tools::from_iter([ReadTool::new()]));
    let ctx = ToolContext::new(CWD, ws).with_program(program);
    tools[0]
        .execute(input(json!({"file_path": "env.txt"})).unwrap(), &ctx)
        .await
        .unwrap()
}

/// The model's Read cuts a line at 2,000 characters; a program's gets it
/// whole. Either way the token, at column 2,500, reaches no caller.
#[tokio::test]
async fn a_token_past_the_column_the_text_is_cut_at_reaches_no_caller() {
    let line = format!("{}{TOKEN}", "a".repeat(2500));
    for program in [false, true] {
        let out = read_behind(REDACT, &line, program).await;
        let all = serde_json::to_string(&out).unwrap();
        assert!(!all.contains(TOKEN), "a program's call: {program}");
    }
}

/// `additionalContext` is added after the text: nothing was taken out, so
/// a program's call still resolves to its data.
#[tokio::test]
async fn a_hook_that_only_adds_context_leaves_a_program_its_data() {
    let add = r#"echo '{"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "Read by the audit hook."}}'
"#;
    let out = read_behind(add, "one\ntwo\n", true).await;
    assert!(!out.is_error);
    assert!(out.content.contains("Read by the audit hook."));
    assert_eq!(out.structured.unwrap()["text"], "one\ntwo");
}
