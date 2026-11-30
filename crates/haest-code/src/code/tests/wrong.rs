//! A program that calls wrong is told, inside the run, what is right: a
//! misspelt tool, a wrong field, a tool called as a global.

use std::sync::Arc;

use haest_core::{ToolRef, Tools, tool::Tool};
use serde_json::json;

use super::{arc, returned, run};
use crate::testkit::Probe;

/// A read-only MCP tool taking `{ q: string, mode?: "a" | "b" }`.
fn search() -> Arc<Probe> {
    let mut p = Probe::new("mcp__s__search", true, 0);
    p.parameters = json!({
        "type": "object",
        "properties": {"q": {"type": "string"}, "mode": {"enum": ["a", "b"]}},
        "required": ["q"]
    });
    Arc::new(p)
}

fn over(p: &Arc<Probe>) -> crate::CodeTool {
    let tools = Tools::from_iter([arc(p)]);
    crate::CodeTool::new(["mcp__s__search"], tools)
}

/// What a program caught from `call`.
async fn caught(p: &Arc<Probe>, call: &str) -> String {
    let code = format!("try {{ await {call}; return 'ran' }} catch (e) {{ return e.message }}");
    let out = run(&over(p), &code).await;
    returned(&out)
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default()
}

#[tokio::test]
async fn an_input_that_does_not_fit_never_runs_and_names_the_signature() {
    let p = search();
    for call in [
        "tools.mcp__s__search({ query: 'x' })",
        "tools.mcp__s__search({ q: 'x', mode: 'c' })",
        "tools.mcp__s__search({ q: 'x', limit: 3 })",
    ] {
        let told = caught(&p, call).await;
        assert!(
            told.contains("Expected: mcp__s__search(args"),
            "{call}: {told}"
        );
    }
    assert_eq!(p.calls(), 0, "no wrong call ran");
    assert_eq!(
        caught(&p, "tools.mcp__s__search({ q: 'x', mode: 'a' })").await,
        "ran"
    );
}

#[tokio::test]
async fn a_misspelt_tool_is_offered_the_right_one() {
    let p = search();
    let told = caught(&p, "tools.search({ q: 'x' })").await;
    assert!(told.contains("mcp__s__search(args"), "{told}");
    assert_eq!(p.calls(), 0);
}

#[tokio::test]
async fn a_tool_called_as_a_global_is_told_to_call_it_through_tools() {
    let p = search();
    let out = run(&over(&p), "return await mcp__s__search({ q: 'x' })").await;
    assert!(out.is_error);
    assert!(
        out.content.contains("tools.mcp__s__search("),
        "{}",
        out.content
    );
    assert!(
        out.content.contains("mcp__s__search(args"),
        "{}",
        out.content
    );
}

#[tokio::test]
async fn a_tool_outside_the_policy_is_still_told_it_cannot_be_called() {
    let p = search();
    let bash = ToolRef::new(Probe::new("Bash", false, 0));
    let tools = Tools::from_iter([arc(&p), bash]);
    let code = crate::CodeTool::new(["mcp__s__search"], tools);
    let out = run(
        &code,
        "try { await tools.Bash({}) } catch (e) { return e.message }",
    )
    .await;
    let told = returned(&out).unwrap_or_default().to_string();
    assert!(told.contains("cannot be called from Code"), "{told}");
}

/// A tool whose name is no identifier is listed as the call that works, and
/// the dotted call a program may still write is told which that is.
#[tokio::test]
async fn a_tool_whose_name_is_no_identifier_is_called_in_brackets_and_a_dotted_call_is_told_so() {
    let name = "mcp__brave-search__web_search";
    let call = format!("tools[\"{name}\"]");
    let p = Arc::new(Probe::new(name, true, 0));
    let code = crate::CodeTool::new([name], Tools::from_iter([arc(&p)]));
    assert!(code.description().contains(&format!("{call}(args")));
    let dotted = run(&code, &format!("return await tools.{name}({{}})")).await;
    assert!(dotted.is_error);
    assert!(dotted.content.contains(&call), "{}", dotted.content);
    assert_eq!(p.calls(), 0);
    let bracketed = run(&code, &format!("return await {call}({{}})")).await;
    assert!(!bracketed.is_error, "{}", bracketed.content);
    assert_eq!(p.calls(), 1);
}
