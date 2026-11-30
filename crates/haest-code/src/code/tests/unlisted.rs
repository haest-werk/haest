//! Tools a host leaves out of the catalog: callable all the same, listed by
//! `describe('prefix*')`, and the description's bytes do not move as they
//! arrive.

use haest_core::{LiveTools, ToolRef, tool::Tool};
use haest_tools::ReadTool;
use serde_json::json;

use super::{returned, run};
use crate::{
    CodeTool, UnlistedTools,
    testkit::{MemWorkspace, Probe, ctx},
};

/// Names a program may call: Read, and two tools of the server `s`.
const NAMES: [&str; 3] = ["Read", "mcp__s__get", "mcp__s__list"];

/// A Code tool over `live` with `NAMES` allowed, `unlisted` left out of the list.
fn code(live: &LiveTools, unlisted: &[UnlistedTools]) -> CodeTool {
    CodeTool::new(NAMES, live.clone()).with_unlisted(unlisted.to_vec())
}

fn group() -> UnlistedTools {
    UnlistedTools::new("mcp__s__*", "tools of the MCP server s")
}

/// Read now, the server's tools later.
fn arrive(live: &LiveTools) {
    live.set_tool(ToolRef::new(Probe::new("mcp__s__list", true, 0)));
    live.set_tool(ToolRef::new(Probe::new("mcp__s__get", true, 0)));
}

#[test]
fn unlisted_tools_leave_the_list_and_the_bytes_stay_as_they_arrive() {
    let (plain, held) = (LiveTools::new(), LiveTools::new());
    for live in [&plain, &held] {
        live.set_tool(ReadTool::default());
    }
    let (listing, holding) = (code(&plain, &[]), code(&held, &[group()]));
    let (listing_before, holding_before) = (listing.description(), holding.description());
    arrive(&plain);
    arrive(&held);

    let listed = listing.description();
    assert_ne!(listed, listing_before, "listed, a tool that arrives shows");
    assert!(listed.contains("mcp__s__get("), "{listed}");
    let held_back = holding.description();
    assert_eq!(held_back, holding_before, "unlisted, the bytes stay");
    assert!(!held_back.contains("mcp__s__get"), "{held_back}");
    assert!(held_back.contains("mcp__s__*"), "{held_back}");
    assert!(
        held_back.contains("\nRead("),
        "the rest is listed: {held_back}"
    );
}

#[tokio::test]
async fn describe_by_pattern_lists_every_matching_signature_and_a_program_calls_one() {
    let live = LiveTools::new();
    live.set_tool(ReadTool::default());
    let code = code(&live, &[group()]);
    let program = "
        const out = {}
        try { describe('mcp__s__*'); out.early = 'answered' } catch (e) { out.early = 'threw' }
        try { describe('nothing__*'); out.none = 'answered' } catch (e) { out.none = 'threw' }
        return out";
    let before = returned(&run(&code, program).await).expect("a value");
    assert_eq!(
        before,
        json!({"early": "threw", "none": "threw"}),
        "never an empty answer"
    );

    arrive(&live);
    let program = "
        const sigs = describe('mcp__s__*')
        const found = [...sigs.matchAll(/^(mcp__s__\\w+)\\(/gm)].map(m => m[1])
        const answer = await tools[found[0]]({})
        return { found, answer, listed: TOOL_NAMES.includes(found[1]), both: describe(['Read', 'mcp__s__*']).length > sigs.length }";
    let after = returned(&run(&code, program).await).expect("a value");
    assert_eq!(after["found"], json!(["mcp__s__get", "mcp__s__list"]));
    assert_eq!(after["answer"], "ok");
    assert_eq!(after["listed"], true);
    assert_eq!(after["both"], true, "a pattern mixes with names");
}

#[tokio::test]
async fn an_unlisted_tool_called_wrong_is_still_told_its_signature() {
    let live = LiveTools::new();
    let mut get = Probe::new("mcp__s__get", true, 0);
    get.parameters =
        json!({"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]});
    live.set_tool(ToolRef::new(get));
    let code = code(&live, &[group()]);
    let out = super::run_in(
        &code,
        "await tools.mcp__s__gte({ id: 'a' })",
        json!({}),
        &ctx(MemWorkspace::from_files::<&str, &str>([])),
    )
    .await;
    assert!(out.is_error);
    assert!(out.content.contains("mcp__s__get("), "{}", out.content);
}
