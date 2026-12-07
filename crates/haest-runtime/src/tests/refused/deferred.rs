//! A refused tool the deferral holds back, and the deferral's own tools
//! (ToolSearch, CallTool), are refused as every other tool is. CallTool
//! and ToolSearch were added outside the guard: refusing either reported
//! success, and CallTool went on reaching the MCP tools.

use std::sync::{Arc, atomic::Ordering};

use haest_core::{
    deferred_tools::DeferMode,
    fs::MemFs,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use haest_settings::Settings;
use serde_json::json;

use super::{Counts, conversation, results, turn};
use crate::{Resume, tests::deferral::connect_stock, tests::hardcoded};

/// [`connect_stock`]'s tool, deferred behind ToolSearch.
const COUNT: &str = "mcp__stock__count";

#[tokio::test]
async fn calltool_is_refused_when_refused() {
    let model = ScriptedProvider::new([
        tool_answer(&[("c1", "CallTool", json!({"name": COUNT, "input": {}}))]),
        text_answer("done"),
    ]);
    let counts = Counts::default();
    let fs = Arc::new(MemFs::new());
    let mut rt = conversation(&fs, hardcoded(), &model, &counts, Resume::New).await;
    let served = connect_stock(&rt).await;
    assert_eq!(rt.set_tool_refused("CallTool", true), Ok(true));
    turn(&mut rt).await;
    assert_eq!(served.load(Ordering::SeqCst), 0, "the MCP tool never ran");
    assert_eq!(counts.asked(), 0, "no mod was asked");
    assert_eq!(results(&rt, "CallTool"), [true]);
}

#[tokio::test]
async fn a_subagents_calltool_is_refused_when_refused() {
    let model = ScriptedProvider::new([
        tool_answer(&[(
            "a1",
            "Agent",
            json!({"description": "count", "prompt": "count it"}),
        )]),
        tool_answer(&[("c1", "CallTool", json!({"name": COUNT, "input": {}}))]),
        text_answer("sub done"),
        text_answer("main done"),
    ]);
    let counts = Counts::default();
    let fs = Arc::new(MemFs::new());
    let settings = Settings {
        agents: true,
        ..hardcoded()
    };
    let mut rt = conversation(&fs, settings, &model, &counts, Resume::New).await;
    let served = connect_stock(&rt).await;
    rt.set_tool_refused("CallTool", true).unwrap();
    turn(&mut rt).await;
    assert_eq!(model.requests().len(), 4, "the subagent ran");
    assert_eq!(served.load(Ordering::SeqCst), 0, "the MCP tool never ran");
}

#[tokio::test]
async fn toolsearch_is_refused_when_refused() {
    let model = ScriptedProvider::new([
        tool_answer(&[(
            "s1",
            "ToolSearch",
            json!({"query": "select:mcp__stock__count"}),
        )]),
        text_answer("done"),
    ]);
    let counts = Counts::default();
    let fs = Arc::new(MemFs::new());
    let mut rt = conversation(&fs, hardcoded(), &model, &counts, Resume::New).await;
    connect_stock(&rt).await;
    assert_eq!(rt.set_tool_refused("ToolSearch", true), Ok(true));
    turn(&mut rt).await;
    assert_eq!(results(&rt, "ToolSearch"), [true]);
}

#[tokio::test]
async fn a_refused_deferred_tool_is_refused_by_name_and_through_calltool() {
    let model = ScriptedProvider::new([
        tool_answer(&[("c1", "CallTool", json!({"name": COUNT, "input": {}}))]),
        tool_answer(&[("d1", COUNT, json!({}))]),
        text_answer("done"),
    ]);
    let counts = Counts::default();
    let fs = Arc::new(MemFs::new());
    let mut rt = conversation(&fs, hardcoded(), &model, &counts, Resume::New).await;
    let served = connect_stock(&rt).await;
    assert_eq!(rt.set_tool_refused(COUNT, true), Ok(true));
    turn(&mut rt).await;
    assert_eq!(results(&rt, "CallTool"), [true], "through CallTool");
    assert_eq!(results(&rt, COUNT), [true], "by name");
    assert_eq!(served.load(Ordering::SeqCst), 0, "the MCP tool never ran");
    assert_eq!(counts.asked(), 0, "no mod was asked");
}

/// A subagent's CallTool is not refused here, only the deferred tool: the
/// guard inside the subagent's deferral is all that stops CallTool running
/// it (CallTool calls its by-name table's tool directly).
#[tokio::test]
async fn a_subagents_refused_deferred_tool_is_refused_by_name_and_through_calltool() {
    let model = ScriptedProvider::new([
        tool_answer(&[(
            "a1",
            "Agent",
            json!({"description": "count", "prompt": "count it"}),
        )]),
        tool_answer(&[("c1", "CallTool", json!({"name": COUNT, "input": {}}))]),
        tool_answer(&[("d1", COUNT, json!({}))]),
        text_answer("sub done"),
        text_answer("main done"),
    ]);
    let counts = Counts::default();
    let fs = Arc::new(MemFs::new());
    let settings = Settings {
        agents: true,
        ..hardcoded()
    };
    let mut rt = conversation(&fs, settings, &model, &counts, Resume::New).await;
    let served = connect_stock(&rt).await;
    assert_eq!(rt.set_tool_refused(COUNT, true), Ok(true));
    turn(&mut rt).await;
    assert_eq!(model.requests().len(), 5, "the subagent made both calls");
    assert_eq!(served.load(Ordering::SeqCst), 0, "the MCP tool never ran");
    assert_eq!(counts.asked(), 0, "no mod was asked");
}

/// In `grow` mode a deferred tool called by name joins the list from the
/// next call; a refused one must not, or refusing it cuts the cache.
#[tokio::test]
async fn a_refused_deferred_tool_called_by_name_leaves_the_list_as_it_was() {
    let model = ScriptedProvider::new([
        tool_answer(&[("d1", COUNT, json!({}))]),
        text_answer("done"),
    ]);
    let counts = Counts::default();
    let fs = Arc::new(MemFs::new());
    let grow = Settings {
        deferred_tools: DeferMode::Grow,
        ..hardcoded()
    };
    let mut rt = conversation(&fs, grow, &model, &counts, Resume::New).await;
    let served = connect_stock(&rt).await;
    rt.set_tool_refused(COUNT, true).unwrap();
    turn(&mut rt).await;
    assert_eq!(results(&rt, COUNT), [true]);
    assert_eq!(served.load(Ordering::SeqCst), 0);
    let requests = model.requests();
    assert_eq!(
        requests[0].tools, requests[1].tools,
        "the list is unchanged"
    );
}
