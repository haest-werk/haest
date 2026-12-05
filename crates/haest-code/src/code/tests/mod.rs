//! Which tools Code may call, and what a run does with them.
//! The output format, promises, inner-call rows and see() are in [`output`],
//! the cap, the gate and the spend of its calls in [`calls`], its deadline in
//! [`stop`].

mod background;
mod calls;
mod catalog;
mod durable;
mod fence;
mod fit;
mod grace;
mod output;
mod program;
mod spill;
mod stop;
mod structured;
mod subagent;
mod unlisted;
mod wind_down;
mod wrong;

use std::sync::Arc;

use async_trait::async_trait;
use haest_core::tool::{JsonMap, OnResume, Tool, ToolContext, ToolError, ToolOutput};
use haest_tools::{
    BashOptions, BashTool, EditTool, FILE_TOOLS, GlobTool, GrepTool, ReadTool, WriteTool,
};
use serde_json::{Value, json};

use super::{CodeOutput, CodeTool, MAX_CALLS, code_callable, code_tool_names};
use crate::testkit::{MemWorkspace, Probe, ctx, input};
use haest_core::{ToolRef, Tools};

fn builtins() -> Tools {
    Tools::from_iter([
        ToolRef::new(ReadTool::default()),
        ToolRef::new(WriteTool::new()),
        ToolRef::new(EditTool::new()),
        ToolRef::new(GrepTool::new()),
        ToolRef::new(GlobTool::new()),
        ToolRef::new(BashTool::new(BashOptions::default())),
    ])
}

/// What haest-runtime allows: the file tools, then the host's `extra` names.
fn allowed(extra: &[&str]) -> Vec<String> {
    FILE_TOOLS
        .iter()
        .chain(extra)
        .map(|s| s.to_string())
        .collect()
}

/// A Code tool over `tools`, the way a host builds it: names from the policy, calls into the list.
fn code_over(tools: impl Into<Tools>, extra: &[&str]) -> CodeTool {
    let tools: Tools = tools.into();
    CodeTool::new(code_tool_names(&tools, &allowed(extra)), tools)
}

async fn run_in(tool: &CodeTool, code: &str, extra: Value, ctx: &ToolContext) -> ToolOutput {
    let mut i = input(extra);
    i.insert("code".into(), json!(code));
    tool.execute(i, ctx).await.expect("Code answers every run")
}

async fn run(tool: &CodeTool, code: &str) -> ToolOutput {
    run_in(
        tool,
        code,
        json!({}),
        &ctx(MemWorkspace::from_files::<&str, &str>([])),
    )
    .await
}

/// What the run printed, inside the fence.
fn printed(content: &str) -> &str {
    CodeOutput::from_content(content).map_or("", |parts| parts.printed)
}

/// haest's own lines, after the fence.
fn own_lines(content: &str) -> Vec<&str> {
    let own = CodeOutput::from_content(content).map_or("", |parts| parts.own);
    own.lines().filter(|l| !l.is_empty()).collect()
}

/// The returned value (`→ ...` up to the end marker): JSON parsed, a plain string as is.
fn returned(out: &ToolOutput) -> Option<Value> {
    let fenced = format!("\n{}", printed(&out.content));
    let at = fenced.find("\n→ ")?;
    let text = fenced[at + "\n→ ".len()..].trim_end();
    Some(serde_json::from_str(text).unwrap_or_else(|_| json!(text)))
}

fn probe(name: &str, read_only: bool, ms: u64) -> Arc<Probe> {
    Arc::new(Probe::new(name, read_only, ms))
}

fn arc(p: &Arc<Probe>) -> ToolRef {
    p.clone().into()
}

/// label, tool, the host's extra names, callable?
type Case = (&'static str, ToolRef, &'static [&'static str], bool);

#[test]
fn code_callable_follows_the_policy() {
    let read = ToolRef::new(ReadTool::default());
    let bash = ToolRef::new(BashTool::new(BashOptions::default()));
    let cases: [Case; 8] = [
        ("Read", read, &[], true),
        ("Grep", ToolRef::new(GrepTool::new()), &[], true),
        ("Write", ToolRef::new(WriteTool::new()), &[], true),
        ("Bash", bash.clone(), &[], false),
        (
            "read-only MCP",
            probe("mcp__s__list", true, 0).into(),
            &[],
            true,
        ),
        (
            "writing MCP",
            probe("mcp__s__send", false, 0).into(),
            &[],
            false,
        ),
        (
            "writing MCP on the allowlist by prefix",
            probe("mcp__s__send", false, 0).into(),
            &["mcp__s__*"],
            true,
        ),
        ("Bash on the allowlist", bash, &["Bash"], true),
    ];
    for (label, tool, extra, want) in cases {
        assert_eq!(
            code_callable(tool.as_ref(), &allowed(extra)),
            want,
            "{label}"
        );
    }
    let read = ReadTool::default();
    assert!(
        !code_callable(&read, &[] as &[&str]),
        "a file tool the host leaves out"
    );
}

#[test]
fn code_never_calls_itself_even_when_allowlisted() {
    assert!(!code_callable(
        &code_over(Tools::new(), &[]),
        &["*".to_string()]
    ));
}

/// A resumed durable run answers a Code call the stop cut off as
/// interrupted when the program may call a tool with side effects: it never
/// runs that program again, so no inner call that already ran runs twice
/// (docs/limitations.md).
#[test]
fn a_cut_off_program_that_may_write_is_reported_not_run_again() {
    let code = code_over(builtins(), &[]);
    assert_eq!(code.on_resume(), OnResume::Report);
    let bash_too = code_over(
        Tools::from_iter([
            ToolRef::new(ReadTool::default()),
            ToolRef::new(BashTool::new(BashOptions::default())),
        ]),
        &["Bash"],
    );
    assert_eq!(bash_too.on_resume(), OnResume::Report);
}

/// A program that may call only read-only tools changes nothing: a resumed
/// durable run runs it again.
#[test]
fn a_cut_off_program_over_read_only_tools_runs_again() {
    let reads = Tools::from_iter([
        ToolRef::new(ReadTool::default()),
        ToolRef::new(GrepTool::new()),
        ToolRef::new(GlobTool::new()),
    ]);
    assert_eq!(code_over(reads.clone(), &[]).on_resume(), OnResume::Rerun);
    // Write is offered beside them, but the host does not let programs call it.
    let offered = reads.with(WriteTool::new());
    let code = CodeTool::new(["Read", "Grep", "Glob"], offered);
    assert_eq!(code.on_resume(), OnResume::Rerun);
}

#[tokio::test]
async fn composes_several_tool_calls_and_returns_only_the_aggregate() {
    let ws = MemWorkspace::from_files([
        ("/p/a.ts", "export const TODO_A = 1\n"),
        ("/p/b.ts", "nothing here\n"),
        ("/p/c.ts", "TODO one\nTODO two\n"),
    ]);
    let code = "const files = (await tools.Grep({ pattern: 'TODO', path: '.', output_mode: 'files_with_matches' }))
         .files.map(f => f.split('/').pop()).sort()
       const counts = {}
       for (const f of files) counts[f] = (await tools.Read({ file_path: f })).text.split('TODO').length - 1
       return counts";
    let out = run_in(&code_over(builtins(), &[]), code, json!({}), &ctx(ws)).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(returned(&out), Some(json!({"a.ts": 1, "c.ts": 2})));
}

#[tokio::test]
async fn a_tool_outside_the_policy_is_refused_into_the_guest_and_never_runs() {
    let bash = probe("Bash", false, 0);
    let tool = code_over(vec![ToolRef::new(ReadTool::default()), arc(&bash)], &[]);
    let code =
        "try { await tools.Bash({ command: 'ls' }); return 'ran' } catch (e) { return 'refused' }";
    assert_eq!(returned(&run(&tool, code).await), Some(json!("refused")));
    assert_eq!(bash.calls(), 0);
}

/// What wraps the model's tools (plan mode, approvals): here, a Write that is always denied.
struct Denied(ToolRef);

#[async_trait]
impl Tool for Denied {
    fn name(&self) -> &str {
        self.0.name()
    }
    fn kind(&self) -> &str {
        self.0.kind()
    }
    fn description(&self) -> String {
        self.0.description()
    }
    fn parameters(&self) -> Value {
        self.0.parameters()
    }
    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        Err(ToolError::Input("plan mode".into()))
    }
}

#[tokio::test]
async fn every_inner_call_goes_through_the_tools_the_model_is_given() {
    let ws = MemWorkspace::from_files([("/p/keep.txt", "")]);
    let wrapped: Tools = Tools::from_iter([
        ToolRef::new(ReadTool::default()),
        ToolRef::new(Denied(ToolRef::new(WriteTool::new()))),
    ]);
    let tool = CodeTool::new(["Read", "Write"], wrapped);
    let code = "try { await tools.Write({ file_path: 'x.txt', content: 'no' }); return 'wrote' } catch (e) { return 'denied' }";
    let out = run_in(&tool, code, json!({}), &ctx(ws.clone())).await;
    assert_eq!(returned(&out), Some(json!("denied")));
    assert_eq!(ws.contents("/p/x.txt").await, None);
}

#[tokio::test]
async fn the_guest_has_no_host_reach_of_its_own() {
    let out = run(
        &code_over(Tools::new(), &[]),
        "return [typeof require, typeof process, typeof fetch, typeof Bun]",
    )
    .await;
    assert_eq!(
        returned(&out),
        Some(json!(["undefined", "undefined", "undefined", "undefined"]))
    );
}

#[tokio::test]
async fn a_syntax_error_is_a_correctable_error_not_a_crash() {
    let out = run(&code_over(Tools::new(), &[]), "return (").await;
    assert!(out.is_error);
}
