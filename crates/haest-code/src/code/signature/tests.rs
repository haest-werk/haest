//! A tool's signature as a program reads it, and the catalog's budget.
//! What a wrong call is told is in [`wrong`].

mod bounds;
mod combined;
mod wrong;

use serde_json::{Value, json};

use super::{Shape, Shapes, summary};

fn shape(name: &str, description: &str, parameters: Value, output: Option<Value>) -> Shape {
    Shape {
        name: name.into(),
        description: description.into(),
        shown: parameters.clone(),
        parameters,
        output,
    }
}

/// The signature part of a line, its summary comment cut off.
fn sig(s: &Shape) -> String {
    let line = s.line();
    line.split("  // ").next().unwrap_or_default().to_string()
}

#[test]
fn a_line_spells_each_field_as_typescript() {
    let params = json!({
        "type": "object",
        "properties": {
            "pattern": {"type": "string", "description": "Regex to find"},
            "mode": {"type": "string", "enum": ["files", "lines"]},
            "head": {"type": "integer"},
            "globs": {"type": "array", "items": {"type": "string"}},
            "kinds": {"type": "array", "items": {"enum": ["a", "b"]}},
            "near": {"type": ["number", "null"]},
            "page": {
                "type": "object",
                "properties": {
                    "size": {"type": "number"},
                    "deeper": {"type": "object", "properties": {"x": {"type": "string"}}}
                },
                "required": ["size"]
            },
            "-i": {"type": "boolean", "description": "A description far too long to ride along inline"}
        },
        "required": ["pattern"]
    });
    let s = shape("Find", "Find text. Then more.", params, None);
    let line = sig(&s);
    // Each field as TypeScript: an optional one marked, an enum as its
    // literals, an array of its items, a name that is no identifier quoted,
    // an object one level in and `{…}` deeper.
    for field in [
        "pattern: string",
        r#""-i"?: boolean"#,
        "globs?: string[]",
        "head?: number",
        r#"kinds?: ("a" | "b")[]"#,
        r#"mode?: "files" | "lines""#,
        "near?: number | null",
        "page?: { size: number; deeper?: {…} }",
    ] {
        assert!(line.contains(field), "{field} is not in: {line}");
    }
    let at = |field: &str| line.find(field).unwrap_or(usize::MAX);
    assert!(
        ["-i", "globs", "head", "kinds", "mode", "near", "page"]
            .iter()
            .all(|optional| at("pattern") < at(optional)),
        "the required field first: {line}"
    );
    // A short description rides along; a long one waits for describe().
    assert!(line.contains("Regex to find"), "{line}");
    assert!(!line.contains("far too long"), "{line}");
    assert!(
        line.starts_with("Find(") && line.ends_with("string"),
        "{line}"
    );
    // The summary is the description's first sentence.
    let summary = s.line().replace(&line, "");
    assert!(summary.contains("Find text."), "{summary}");
    assert!(!summary.contains("Then more"), "{summary}");
}

#[test]
fn no_required_field_makes_the_args_optional() {
    let s = shape("List", "", json!({"type": "object"}), None);
    assert_eq!(s.line(), "List(args?: {}): string");
}

#[test]
fn a_local_ref_resolves_and_a_remote_one_or_a_cycle_is_unknown() {
    let params = json!({
        "type": "object",
        "$defs": {
            "Pt": {"type": "object", "properties": {"x": {"type": "number"}}, "required": ["x"]},
            "Node": {"type": "object", "properties": {"next": {"$ref": "#/$defs/Node"}}}
        },
        "properties": {
            "at": {"$ref": "#/$defs/Pt"},
            "far": {"$ref": "https://example.com/schema.json"},
            "gone": {"$ref": "#/$defs/Missing"}
        }
    });
    let s = shape("Go", "", params, None);
    assert_eq!(
        sig(&s),
        "Go(args?: { at?: { x: number }; far?: unknown; gone?: unknown }): string"
    );
    let cyclic = json!({
        "$defs": {"Node": {"type": "object", "properties": {"next": {"$ref": "#/$defs/Node"}}}},
        "$ref": "#/$defs/Node"
    });
    let s = shape("Walk", "", json!({"type": "object"}), Some(cyclic));
    assert_eq!(sig(&s), "Walk(args?: {}): { next?: unknown }");
}

#[test]
fn a_declaration_has_the_whole_description_and_every_fields_constraints() {
    let params = json!({
        "type": "object",
        "properties": {
            "n": {"type": "integer", "description": "How many", "minimum": 1, "maximum": 50, "default": 10},
            "id": {"type": "string", "pattern": "^[a-z]+$"},
            "opts": {"type": "object", "properties": {"deep": {"type": "object", "properties": {"x": {"type": "string", "description": "the x"}}}}}
        },
        "required": ["id"]
    });
    let description = "First sentence. Second sentence.\n\nA whole paragraph more.";
    let d = shape("Pick", description, params, None).declaration();
    assert!(d.starts_with(description), "{d}");
    for part in [
        "Pick(args: {",
        "/** How many Default: 10. Min 1. Max 50. */",
        "n?: number;",
        "/** Pattern: /^[a-z]+$/. */",
        "id: string;",
        "/** the x */",
        "x?: string;",
        "}): string",
    ] {
        assert!(d.contains(part), "{part} not in:\n{d}");
    }
    assert!(!d.contains('…'), "a declaration elides nothing:\n{d}");
}

#[test]
fn a_summary_is_the_first_sentence_on_one_line_and_short() {
    assert_eq!(summary("Reads a file. Then more."), "Reads a file.");
    assert_eq!(
        summary("Lists files, e.g. src. More."),
        "Lists files, e.g. src."
    );
    assert_eq!(summary("  One line\nsecond line"), "One line");
    let long = "word ".repeat(60);
    let s = summary(&long);
    assert!(s.ends_with('…') && s.chars().count() <= 121, "{s}");
}

fn tool(name: &str) -> Shape {
    let params =
        json!({"type": "object", "properties": {"q": {"type": "string"}}, "required": ["q"]});
    shape(name, &format!("The {name} tool."), params, None)
}

fn shapes(names: &[&str]) -> Shapes {
    Shapes {
        list: names.iter().map(|n| tool(n)).collect(),
        others: Vec::new(),
        unlisted: Vec::new(),
    }
}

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
    let catalog = a.catalog(super::CATALOG_TOKENS);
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
    assert_eq!(
        catalog,
        b.catalog(super::CATALOG_TOKENS),
        "same tools, same bytes"
    );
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
fn describe_answers_a_name_or_a_list_and_refuses_one_not_callable() {
    let s = shapes(&["Read", "Grep"]);
    let declared = |name: &str| s.get(name).map(Shape::declaration).unwrap_or_default();
    let one = s.describe("\"Read\"").unwrap();
    assert_eq!(one, declared("Read"));
    let both = s.describe("[\"Read\",\"Grep\"]").unwrap();
    assert!(both.starts_with(&declared("Read")), "{both}");
    assert!(both.ends_with(&declared("Grep")), "{both}");
    assert!(both.len() > declared("Read").len() + declared("Grep").len());
    let refused = s.describe("\"Bash\"").unwrap_err();
    assert!(refused.contains("Bash"), "{refused}");
    assert!(s.describe("null").is_err());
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
    let catalog = all.catalog(super::CATALOG_TOKENS);
    assert!(catalog.chars().count() <= super::CATALOG_TOKENS * 4);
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
                super::overflow_len(n, name_chars, named),
                super::overflow(&rest, named).chars().count(),
                "{n} {named}"
            );
        }
    }
}
