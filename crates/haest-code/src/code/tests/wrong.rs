//! A program that calls wrong is told, inside the run, what is right: a
//! misspelt tool, a wrong field, a tool called as a global.

use std::sync::Arc;

use haest_core::{Tools, tool::Tool};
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

/// The tool's signature as the model reads it in Code's description: its
/// catalog line, less the summary.
fn signature(code: &crate::CodeTool, name: &str) -> String {
    let description = code.description();
    let line = description
        .lines()
        .find(|l| l.starts_with(&format!("{name}(")))
        .expect("the tool's line");
    line.split("  // ").next().unwrap_or_default().to_string()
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
        let signature = signature(&over(&p), "mcp__s__search");
        assert!(told.contains(&signature), "{call}: {told}");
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
    let signature = signature(&over(&p), "mcp__s__search");
    assert!(told.contains(&signature), "{told}");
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
    let signature = signature(&over(&p), "mcp__s__search");
    assert!(out.content.contains(&signature), "{}", out.content);
    assert_eq!(p.calls(), 0);
}

/// A real tool the host keeps from Code is not a misspelt name: its answer
/// is its own, and it never runs.
#[tokio::test]
async fn a_tool_outside_the_policy_is_told_apart_from_an_unknown_name() {
    let p = search();
    let bash = Arc::new(Probe::new("Bash", false, 0));
    let tools = Tools::from_iter([arc(&p), arc(&bash)]);
    let code = crate::CodeTool::new(["mcp__s__search"], tools);
    let told = |name: &'static str| {
        let code = &code;
        async move {
            let program =
                format!("try {{ await tools.{name}({{}}) }} catch (e) {{ return e.message }}");
            let out = run(code, &program).await;
            returned(&out).unwrap_or_default().to_string()
        }
    };
    let (kept_out, unknown) = (told("Bash").await, told("Bish").await);
    assert!(kept_out.contains("Bash"), "{kept_out}");
    assert_ne!(kept_out.replace("Bash", "Bish"), unknown);
    assert_eq!(bash.calls(), 0);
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

/// A variable the program never defined is the program's bug, and reads the
/// same whether or not a callable tool's name holds the word.
#[tokio::test]
async fn an_undefined_variable_is_not_turned_into_a_hint_at_a_tool_whose_name_holds_it() {
    let program = "return data.length";
    let named = Arc::new(Probe::new("mcp__db__get-data", true, 0));
    let with = crate::CodeTool::new(["mcp__db__get-data"], Tools::from_iter([arc(&named)]));
    let plain = Arc::new(Probe::new("mcp__db__rows", true, 0));
    let without = crate::CodeTool::new(["mcp__db__rows"], Tools::from_iter([arc(&plain)]));
    let (with, without) = (run(&with, program).await, run(&without, program).await);
    assert!(with.is_error);
    let parts = |out: &haest_core::tool::ToolOutput| {
        crate::CodeOutput::from_content(&out.content)
            .map(|p| (p.printed.to_string(), p.own.to_string()))
    };
    assert!(parts(&with).is_some());
    assert_eq!(parts(&with), parts(&without));
}

/// A call given something other than one object is told the call that
/// works: in brackets for a name that cannot follow a dot. A name no tool
/// has is unknown whatever it was given.
#[tokio::test]
async fn a_call_given_no_object_is_told_the_call_that_works() {
    let name = "mcp__brave-search__web_search";
    let p = Arc::new(Probe::new(name, true, 0));
    let code = crate::CodeTool::new([name], Tools::from_iter([arc(&p)]));
    let program =
        format!("try {{ await tools[\"{name}\"]('rust') }} catch (e) {{ return e.message }}");
    let told = returned(&run(&code, &program).await).unwrap_or_default();
    let told = told.as_str().unwrap_or_default();
    assert!(told.contains(&format!("tools[\"{name}\"](")), "{told}");
    assert!(!told.contains(&format!("tools.{name}")), "{told}");
    assert_eq!(p.calls(), 0);
    let s = search();
    let told = caught(&s, "tools.mcp__s__search('x')").await;
    assert!(told.contains("tools.mcp__s__search("), "{told}");
    assert_eq!(
        caught(&s, "tools.nope('x')").await,
        caught(&s, "tools.nope({})").await
    );
    assert_eq!(s.calls(), 0);
}
