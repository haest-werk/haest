//! What the time a cut-off run gives its side-by-side calls lets through:
//! only the calls already running get it.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use haest_core::{
    ToolRef, Tools,
    run::{MemoryRunStore, RunKey},
};
use haest_tools::WriteTool;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{code_over, run_in, stop::Member};
use crate::{
    CodeTool,
    testkit::{MemWorkspace, Probe, ctx},
};

/// Each item: one side-by-side call (a subagent's), then a write. The
/// first item's call ends at once, so its write waits for the second
/// item's call, which works until it is stopped.
const PIPELINE: &str = "await Promise.all([['mcp__s__quick', 'a.txt'], ['mcp__s__member', 'b.txt']].map(async ([agent, file]) => {
    await tools[agent]({});
    await tools.Write({ file_path: file, content: 'x' });
}));
return 'done'";

/// Code over the pipeline's tools: a side-by-side call that ends at once,
/// `member`, and Write.
fn pipeline(member: &Arc<Member>) -> CodeTool {
    let mut quick = Probe::new("mcp__s__quick", false, 0);
    quick.together = true;
    let tools = Tools::from_iter([
        ToolRef::new(quick),
        ToolRef::from(member.clone()),
        ToolRef::new(WriteTool::new()),
    ]);
    code_over(tools, &["mcp__s__quick", "mcp__s__member"])
}

/// A write still waiting for a side-by-side call when the program hits its
/// deadline never runs: the time the cut gives is for the calls already
/// running, and the write is not among them. It is on no record either: it
/// never started.
#[tokio::test]
async fn a_write_waiting_for_a_side_by_side_call_at_the_deadline_never_runs() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let ws = MemWorkspace::from_files::<&str, &str>([]);
    let c = ctx(ws.clone())
        .with_tool_call_id("c1")
        .with_durable_run(key.clone(), store.clone());
    let member = Member::new();
    let out = run_in(&pipeline(&member), PIPELINE, json!({"timeout": 1000}), &c).await;
    assert!(out.is_error, "{}", out.content);
    assert_eq!(member.running(), 1, "the second item's call ran");
    assert_eq!(ws.contents("/p/a.txt").await, None, "the write ran");
    let lines = store.lines(&key);
    let starts = lines.iter().filter(|l| l.contains("\"start\"")).count();
    assert_eq!(starts, 2, "the two side-by-side calls: {lines:#?}");
    assert!(!lines.iter().any(|l| l.contains("Write")), "{lines:#?}");
}

/// The same at the caller's stop (the human's interrupt, a suspend).
#[tokio::test]
async fn a_write_waiting_for_a_side_by_side_call_at_the_callers_stop_never_runs() {
    let ws = MemWorkspace::from_files::<&str, &str>([]);
    let member = Member::new();
    let cancel = CancellationToken::new();
    let c = ctx(ws.clone()).with_cancel(cancel.clone());
    let running = member.clone();
    tokio::spawn(async move {
        while running.running() < 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // The first item's write has reached the gate by now.
        tokio::time::sleep(Duration::from_millis(100)).await;
        cancel.cancel();
    });
    let out = run_in(&pipeline(&member), PIPELINE, json!({}), &c).await;
    assert!(out.is_error, "{}", out.content);
    assert_eq!(ws.contents("/p/a.txt").await, None, "the write ran");
}

/// A read that ignores its stop does not hold the result back once the
/// side-by-side calls have ended: it is dropped with them, not kept for
/// the whole of the time a cut gives.
#[tokio::test]
async fn a_read_still_running_is_dropped_once_the_side_by_side_calls_ended() {
    let member = Member::new();
    let deaf = Probe::new("mcp__s__deaf", true, 60_000);
    let tools = Tools::from_iter([ToolRef::from(member.clone()), ToolRef::new(deaf)]);
    let code = code_over(tools, &["mcp__s__member"]);
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    let started = Instant::now();
    let out = run_in(
        &code,
        "await Promise.all([tools.mcp__s__member({}), tools.mcp__s__deaf({})])",
        json!({"timeout": 1000}),
        &c,
    )
    .await;
    assert!(out.is_error, "{}", out.content);
    assert_eq!(out.child_cost_usd, Some(1.0), "the stopped call's spend");
    // The deadline's second, the 30 ms the stopped call takes, and room.
    let took = started.elapsed();
    assert!(took < Duration::from_millis(2500), "{took:?}");
}
