//! What a program's call resolves to: a tool's value when it declares one
//! (also for a failed call that carries one), else its text; a failed call
//! with no value throws.

use haest_core::{ToolRef, Tools, tool::ToolOutput};
use serde_json::json;

use super::{builtins, code_over, returned, run, run_in};
use crate::testkit::{MemWorkspace, Probe, ctx};

fn valued(name: &str, answer: ToolOutput, schema: bool) -> ToolRef {
    let mut p = Probe::new(name, true, 0);
    p.answer = answer;
    if schema {
        p.output_schema = Some(json!({"type": "object", "properties": {"n": {"type": "number"}}}));
    }
    ToolRef::new(p)
}

#[tokio::test]
async fn a_command_that_exits_non_zero_resolves_to_what_it_did() {
    // The memory workspace has no shell: every command exits 127.
    let code =
        "const r = await tools.Bash({ command: 'make' }); return [r.exitCode, typeof r.stdout]";
    let out = run_in(
        &code_over(builtins(), &["Bash"]),
        code,
        json!({}),
        &ctx(MemWorkspace::from_files::<&str, &str>([])),
    )
    .await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(returned(&out), Some(json!([127, "string"])));
}

#[tokio::test]
async fn a_declared_value_resolves_a_failed_call_too_and_text_stays_text() {
    let failed_with_value = ToolOutput::error("bad").with_structured(json!({"n": 7}));
    let text_with_value = ToolOutput::text("ok").with_structured(json!({"n": 1}));
    let tools = Tools::from_iter([
        valued("mcp__s__v", failed_with_value, true),
        valued("mcp__s__t", text_with_value, false),
        valued("mcp__s__e", ToolOutput::error("nope"), true),
    ]);
    let code = "const v = await tools.mcp__s__v({})
       const t = await tools.mcp__s__t({})
       let e = 'resolved'
       try { await tools.mcp__s__e({}) } catch (err) { e = err.message }
       return { v, t, e }";
    let out = run(&code_over(tools, &[]), code).await;
    assert_eq!(
        returned(&out),
        Some(json!({"v": {"n": 7}, "t": "ok", "e": "nope"}))
    );
}
