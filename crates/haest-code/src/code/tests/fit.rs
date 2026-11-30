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
