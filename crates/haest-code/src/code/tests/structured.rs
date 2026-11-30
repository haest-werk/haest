//! What a program's call resolves to: a tool's value when it declares one
//! (also for a failed call that carries one), else its text; a failed call
//! with no value throws.

use haest_core::{
    ToolRef, Tools,
    tool::{ToolContext, ToolOutput},
};
use haest_workspace::RealWorkspace;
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

/// Grep's paths and Glob's are in one form, absolute: a program that joins
/// the two by path finds the matches. On the real disk with the real rg.
#[tokio::test]
async fn a_program_joins_grep_matches_with_glob_files_by_path() {
    let has_rg = std::process::Command::new("rg")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_rg {
        eprintln!("rg is not installed: skipping the real-rg join test");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in [
        ("src/a.ts", "const needle = 1\n"),
        ("src/b.ts", "x\nneedle()\n"),
        ("src/c.md", "needle in prose\n"),
        ("src/d.ts", "nothing\n"),
    ] {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let ws = RealWorkspace::new(std::env::vars().collect());
    let c = ToolContext::new(dir.path(), ws);
    let code = "const ts = new Set((await tools.Glob({ pattern: 'src/**/*.ts' })).files)
       const hits = (await tools.Grep({ pattern: 'needle', output_mode: 'content' })).matches
       const counts = (await tools.Grep({ pattern: 'needle', output_mode: 'count' })).counts
       return [
         hits.filter(m => ts.has(m.path)).map(m => m.path.split('/').pop()).sort(),
         counts.filter(n => ts.has(n.path)).length,
       ]";
    let out = run_in(&code_over(builtins(), &[]), code, json!({}), &c).await;
    assert_eq!(
        returned(&out),
        Some(json!([["a.ts", "b.ts"], 2])),
        "{}",
        out.content
    );
}
