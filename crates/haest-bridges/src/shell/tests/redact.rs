//! A redaction hook in the Claude dialect reads only a call's text
//! (`tool_response`): the output it finds nothing in must hold nothing
//! more, in its text or in its data.

use std::sync::Arc;

use haest_core::{Tools, fs::MemFs, tool::input, workspace::WorkspaceMode};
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

/// The model's Read cuts a line at 2,000 characters; a program's gets it
/// whole. Either way the token, at column 2,500, reaches no caller.
#[tokio::test]
async fn a_token_past_the_column_the_text_is_cut_at_reaches_no_caller() {
    let line = format!("{}{TOKEN}", "a".repeat(2500));
    let files = MemFs::from_files([("/p/env.txt", line)]);
    let ws = Arc::new(SandboxWorkspace::over(files));
    let (_dir, hook) = script(REDACT);
    let redact = Binding::<ToolAfterPayload>::new(hook.with_dialect(Claude));
    let mods = Mods::new(
        env(TestUi::new(), WorkspaceMode::Real),
        [HookSet::new().on_tool_after(redact)],
    );
    let tools = wrapped(mods, Tools::from_iter([ReadTool::new()]));
    for program in [false, true] {
        let ctx = haest_core::ToolContext::new(CWD, ws.clone()).with_program(program);
        let out = tools[0]
            .execute(input(json!({"file_path": "env.txt"})).unwrap(), &ctx)
            .await
            .unwrap();
        let all = serde_json::to_string(&out).unwrap();
        assert!(!all.contains(TOKEN), "a program's call: {program}");
    }
}
