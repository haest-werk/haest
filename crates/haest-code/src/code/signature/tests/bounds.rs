//! A schema is a server's to write: its rendering is bounded however it
//! nests or refers to itself, and what is past the bound is left out.

use serde_json::{Map, Value, json};

use super::{field, shape, sig};

/// `depth` definitions, each an object whose two fields are the next one.
fn doubling(depth: usize) -> Value {
    let mut defs = Map::new();
    for i in 0..depth {
        let next = json!({"$ref": format!("#/$defs/D{}", i + 1)});
        defs.insert(
            format!("D{i}"),
            json!({"type": "object", "properties": {"a": next.clone(), "b": next}}),
        );
    }
    defs.insert(format!("D{depth}"), json!({"type": "string"}));
    json!({"$ref": "#/$defs/D0", "$defs": defs})
}

/// 22 definitions of 2 KB spell out four million fields: a line and a
/// declaration stay a size a model can read.
#[test]
fn definitions_that_double_at_every_level_render_to_a_bounded_size() {
    let schema = doubling(22);
    let as_result = shape(
        "mcp__s__tree",
        "",
        json!({"type": "object"}),
        Some(schema.clone()),
    );
    assert!(as_result.line().chars().count() < 20_000);
    assert!(as_result.declaration().chars().count() < 200_000);
    let mut params = schema;
    params["type"] = json!("object");
    let as_input = shape("mcp__s__tree", "", params, None);
    assert!(as_input.line().chars().count() < 20_000);
    assert!(as_input.declaration().chars().count() < 200_000);
}

/// A chain of references is followed a few links, not to the end of the
/// stack.
#[test]
fn a_long_chain_of_references_ends_as_unknown() {
    let links = 2_000;
    let mut defs = Map::new();
    for i in 0..links {
        defs.insert(
            format!("D{i}"),
            json!({"$ref": format!("#/$defs/D{}", i + 1)}),
        );
    }
    defs.insert(format!("D{links}"), json!({"type": "string"}));
    let params = json!({
        "type": "object",
        "properties": {"x": {"$ref": "#/$defs/D0"}, "near": {"$ref": format!("#/$defs/D{}", links - 2)}},
        "$defs": defs
    });
    let s = shape("mcp__s__t", "", params, None);
    let (line, declared) = (sig(&s), s.declaration());
    // Two links from the end is followed; two thousand are not.
    assert_eq!(field(&line, "near"), "string");
    assert_eq!(field(&declared, "near"), "string");
    assert_ne!(field(&line, "x"), "string");
    assert_ne!(field(&declared, "x"), "string");
}

/// Two definitions that refer to each other end where the first comes
/// round again; one referred to from two fields is whole in both.
#[test]
fn a_cycle_through_two_definitions_ends_and_a_shared_one_is_whole_twice() {
    let params = json!({
        "type": "object",
        "$defs": {
            "A": {"type": "object", "properties": {"b": {"$ref": "#/$defs/B"}}},
            "B": {"type": "object", "properties": {"a": {"$ref": "#/$defs/A"}, "n": {"type": "number"}}},
            "Pt": {"type": "object", "properties": {"x": {"type": "number"}}, "required": ["x"]}
        },
        "properties": {
            "from": {"$ref": "#/$defs/Pt"},
            "to": {"$ref": "#/$defs/Pt"}
        }
    });
    let line = sig(&shape("Move", "", params.clone(), None));
    assert_eq!(field(&line, "x"), "number");
    assert_eq!(field(&line, "from"), field(&line, "to"));
    assert!(field(&line, "to").contains("x: number"), "{line}");
    let mut cyclic = params;
    cyclic["properties"] = json!({"start": {"$ref": "#/$defs/A"}});
    let d = shape("Walk", "", cyclic, None).declaration();
    assert!(d.contains("a?: unknown"), "{d}");
    assert!(d.contains("n?: number"), "{d}");
}

/// A result reads whole three objects down, which holds every built-in
/// tool's; deeper it is elided on the line, and `describe()` spells it out.
#[test]
fn the_result_type_is_whole_three_objects_down_and_elided_deeper() {
    let nest = |fields: Value| json!({"type": "object", "properties": fields});
    let out = nest(json!({"a": nest(json!({"b": nest(json!({"c": {"type": "string"}}))}))}));
    let line = sig(&shape("Deep", "", json!({"type": "object"}), Some(out)));
    assert_eq!(field(&line, "c"), "string");
    assert!(!line.contains('…'), "{line}");
    let mut deep = json!({"type": "string"});
    for name in ["f", "e", "d", "c", "b", "a"] {
        deep = nest(json!({ name: deep }));
    }
    let s = shape("Deeper", "", json!({"type": "object"}), Some(deep));
    assert!(sig(&s).ends_with("{…} } } } }"), "{}", sig(&s));
    assert!(s.declaration().contains("f?: string"));
}

/// A type the rendering stopped at (too many schemas, a chain of references
/// too long, a definition met inside itself) is not one the schema leaves
/// open: it reads differently, so a declaration cut short does not pass for
/// the whole.
#[test]
fn a_type_a_bound_stopped_does_not_read_as_one_the_schema_leaves_open() {
    let links = 40;
    let mut defs = Map::new();
    for i in 0..links {
        defs.insert(
            format!("D{i}"),
            json!({"$ref": format!("#/$defs/D{}", i + 1)}),
        );
    }
    defs.insert(format!("D{links}"), json!({"type": "string"}));
    defs.insert(
        "Node".into(),
        json!({"type": "object", "properties": {"next": {"$ref": "#/$defs/Node"}}}),
    );
    let params = json!({
        "type": "object",
        "properties": {
            "open": {},
            "far": {"$ref": "#/$defs/D0"},
            "node": {"$ref": "#/$defs/Node"}
        },
        "$defs": defs
    });
    let s = shape("mcp__s__t", "", params, None);
    for text in [sig(&s), s.declaration()] {
        let open = field(&text, "open");
        assert_eq!(open, "unknown", "{text}");
        assert_ne!(field(&text, "far"), open, "{text}");
        assert_ne!(field(&text, "next"), open, "{text}");
    }
    // Every leaf of this schema is a string: no field of it is open, also
    // where the declaration ran out of schemas to spell.
    let declared = shape(
        "mcp__s__tree",
        "",
        json!({"type": "object"}),
        Some(doubling(22)),
    )
    .declaration();
    let open: Vec<&str> = (declared.lines())
        .filter(|l| l.trim_end().ends_with(": unknown;"))
        .collect();
    assert!(declared.lines().count() > 1_000);
    assert_eq!(open.len(), 0, "{}", open[..open.len().min(3)].join("\n"));
}
