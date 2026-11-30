//! The catalog: its order, and what it does past its budget.

use serde_json::{Value, json};

use super::{shape, shapes, tool};
use crate::code::signature::{CATALOG_TOKENS, Shape, Shapes, overflow, overflow_len};

#[test]
fn the_catalog_lists_own_tools_then_mcp_tools_by_server_whatever_order_they_came_in() {
    let a = shapes(&[
        "Read",
        "mcp__zeta__get",
        "Grep",
        "mcp__alpha__b",
        "mcp__alpha__a",
    ]);
    let b = shapes(&[
        "Read",
        "mcp__alpha__a",
        "Grep",
        "mcp__zeta__get",
        "mcp__alpha__b",
    ]);
    let catalog = a.catalog(CATALOG_TOKENS);
    let order: Vec<&str> = catalog
        .lines()
        .map(|l| l.split('(').next().unwrap_or_default())
        .collect();
    assert_eq!(
        order,
        [
            "Read",
            "Grep",
            "mcp__alpha__a",
            "mcp__alpha__b",
            "mcp__zeta__get"
        ]
    );
    assert_eq!(catalog, b.catalog(CATALOG_TOKENS), "same tools, same bytes");
}

#[test]
fn past_its_budget_the_catalog_names_the_rest_or_only_counts_them() {
    let names: Vec<String> = (0..20).map(|i| format!("mcp__s__tool{i:02}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let all = shapes(&refs);
    let budget = 150;
    let named = all.catalog(budget);
    assert!(named.chars().count() <= budget * 4, "{named}");
    let last = named.lines().last().unwrap_or_default();
    let (kept, rest) = (named.lines().count() - 1, 20 - (named.lines().count() - 1));
    assert!(kept > 0, "{named}");
    assert!(last.starts_with(&format!("+{rest} more: ")), "{last}");
    assert!(last.contains("mcp__s__tool19"), "{last}");
    let tiny = all.catalog(30);
    assert!(tiny.chars().count() <= 120, "{tiny}");
    let last = tiny.lines().last().unwrap_or_default();
    let shown = tiny.lines().count() - 1;
    assert_eq!(last, format!("+{} more (describe(...))", 20 - shown));
}

#[test]
fn a_line_too_big_for_the_budget_goes_alone_and_the_rest_are_still_listed() {
    // A line spells out 200 schemas at most: these names make that many
    // fields more than the budget holds.
    let fields: serde_json::Map<String, Value> = (0..600)
        .map(|i| {
            (
                format!("field_{i:03}_with_a_name_long_enough_to_take_its_room"),
                json!({"type": "string", "description": "a field"}),
            )
        })
        .collect();
    let huge = json!({"type": "object", "properties": fields});
    let mut list = vec![tool("Read")];
    list.push(shape(
        "mcp__a__huge",
        "Everything.",
        json!({"type": "object"}),
        Some(huge),
    ));
    list.extend((1..=5).map(|i| tool(&format!("mcp__b__t{i}"))));
    let all = Shapes {
        list,
        others: Vec::new(),
        unlisted: Vec::new(),
    };
    let catalog = all.catalog(CATALOG_TOKENS);
    assert!(catalog.chars().count() <= CATALOG_TOKENS * 4);
    let listed: Vec<&str> = catalog
        .lines()
        .map(|l| l.split('(').next().unwrap_or_default())
        .collect();
    assert_eq!(
        listed[..listed.len() - 1],
        [
            "Read",
            "mcp__b__t1",
            "mcp__b__t2",
            "mcp__b__t3",
            "mcp__b__t4",
            "mcp__b__t5"
        ],
        "{catalog}"
    );
    let last = listed.last().copied().unwrap_or_default();
    assert!(last.starts_with("+1 more: mcp__a__huge"), "{last}");
}

#[test]
fn the_overflow_line_is_as_long_as_measured() {
    for n in [1, 2, 9, 10, 120] {
        let names: Vec<String> = (0..n).map(|i| format!("mcp__s__t{i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let all = shapes(&refs);
        let rest: Vec<&Shape> = all.list.iter().collect();
        let name_chars = names.iter().map(|s| s.chars().count()).sum();
        for named in [true, false] {
            assert_eq!(
                overflow_len(n, name_chars, named),
                overflow(&rest, named).chars().count(),
                "{n} {named}"
            );
        }
    }
}
