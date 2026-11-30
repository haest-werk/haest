//! Groups unlisted only past the budget (`with_unlisted_to_fit`): a catalog
//! that fits lists everything, one that does not lets its largest groups go
//! first, and the budget is where that turns.

use haest_core::{ToolRef, Tools, tool::Tool};
use haest_tools::ReadTool;

use crate::{CodeTool, UnlistedTools, testkit::Probe};

/// Read, a small server (`mcp__small__a`, `_b`) and a big one (`mcp__big__t00` .. `t39`).
fn tools() -> Tools {
    let small = ["mcp__small__a", "mcp__small__b"].map(String::from);
    let big = (0..40).map(|i| format!("mcp__big__t{i:02}"));
    let mut tools = Tools::from_iter([ToolRef::new(ReadTool::default())]);
    for name in small.into_iter().chain(big) {
        tools.push(Probe::new(&name, true, 0));
    }
    tools
}

fn groups() -> [UnlistedTools; 2] {
    [
        UnlistedTools::new("mcp__small__*", "tools of the MCP server small"),
        UnlistedTools::new("mcp__big__*", "tools of the MCP server big"),
    ]
}

/// The Code tool over [`tools`], every one callable, held to `tokens`.
fn code(tokens: usize) -> CodeTool {
    let tools = tools();
    let names: Vec<String> = tools.iter().map(|t| t.name().to_string()).collect();
    CodeTool::new(names, tools).with_catalog_tokens(tokens)
}

#[test]
fn a_catalog_that_fits_is_the_same_bytes_as_with_no_groups() {
    let roomy = 100_000;
    assert_eq!(
        code(roomy).with_unlisted_to_fit(groups()).description(),
        code(roomy).description()
    );
}

#[test]
fn past_the_budget_the_big_server_leaves_and_the_small_one_stays() {
    let tight = code(250).with_unlisted_to_fit(groups()).description();
    assert!(tight.contains("mcp__small__a("), "{tight}");
    assert!(!tight.contains("mcp__big__t00"), "{tight}");
    assert!(
        tight.contains("mcp__big__*"),
        "its line stands for it: {tight}"
    );
    assert!(!tight.contains("mcp__small__*"), "{tight}");
    assert!(
        !tight.lines().any(|l| l.starts_with('+')),
        "nothing is cut: {tight}"
    );
}

#[test]
fn the_budget_is_where_the_catalog_turns() {
    let listed = |tokens| {
        code(tokens)
            .with_unlisted_to_fit(groups())
            .description()
            .contains("mcp__big__t00(")
    };
    assert!(!listed(250));
    assert!(listed(5_000), "a bigger budget lists the big server");
}

/// A budget past any list's size is no budget: every line, nothing cut,
/// no server out; with no tool at all too.
#[test]
fn no_budget_lists_every_line_and_cuts_none() {
    for tokens in [usize::MAX, usize::MAX / 4 + 1, 1 << 62] {
        let whole = code(tokens).description();
        for name in ["Read(", "mcp__small__a(", "mcp__big__t39("] {
            assert!(whole.contains(name), "{tokens}: {name}");
        }
        assert!(!whole.lines().any(|l| l.starts_with('+')), "{tokens}");
        let auto = code(tokens).with_unlisted_to_fit(groups()).description();
        assert_eq!(auto, whole, "{tokens}: no server out");
    }
    let empty = CodeTool::new(Vec::<String>::new(), Tools::new()).with_catalog_tokens(usize::MAX);
    assert!(!empty.description().lines().any(|l| l.starts_with('+')));
}

/// Read, `Huge` (a host tool whose result type alone is past the default
/// budget: a line spells out 200 schemas at most, and these names make
/// that many fields more than it holds) and a small server,
/// `mcp__small__a` .. `c`.
fn with_huge() -> CodeTool {
    let fields: serde_json::Map<String, serde_json::Value> = (0..600)
        .map(|i| {
            let field = serde_json::json!({"type": "string", "description": "a field"});
            let name = format!("field_{i:03}_with_a_name_long_enough_to_take_its_room");
            (name, field)
        })
        .collect();
    let mut huge = Probe::new("Huge", true, 0);
    huge.output_schema = Some(serde_json::json!({"type": "object", "properties": fields}));
    let mut tools = Tools::from_iter([ToolRef::new(ReadTool::default()), ToolRef::new(huge)]);
    for name in ["mcp__small__a", "mcp__small__b", "mcp__small__c"] {
        tools.push(Probe::new(name, true, 0));
    }
    let names: Vec<String> = tools.iter().map(|t| t.name().to_string()).collect();
    CodeTool::new(names, tools)
}

/// A line no list of that budget holds is cut alone, as the catalog cuts
/// it; taking a server out would not list it, so none goes.
#[test]
fn a_line_too_big_for_any_list_takes_no_server_out() {
    let all = with_huge().description();
    assert!(all.contains("mcp__small__a("), "{all}");
    assert!(all.lines().any(|l| l.starts_with("+1 more: Huge")), "{all}");
    let small = UnlistedTools::new("mcp__small__*", "tools of the MCP server small");
    assert_eq!(with_huge().with_unlisted_to_fit([small]).description(), all);
}

/// With every server out the rest still does not fit: the servers are
/// their lines and the catalog cuts what is left to `+N more`.
#[test]
fn a_budget_too_small_with_every_server_out_still_cuts_the_rest() {
    let tiny = code(10).with_unlisted_to_fit(groups()).description();
    assert!(tiny.contains("mcp__small__*"), "{tiny}");
    assert!(tiny.contains("mcp__big__*"), "{tiny}");
    assert!(!tiny.contains("mcp__small__a("), "{tiny}");
    assert!(
        tiny.lines().any(|l| l.starts_with("+1 more: Read")),
        "{tiny}"
    );
}
