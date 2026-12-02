//! [`fit_value`]: a value against a schema, strictly, at every level.
//! [`fit_input`]'s reading is haest-code's Code tests' (`signature/tests`).

use serde_json::{Value, json};

use super::{fit_input, fit_value};

fn findings() -> Value {
    json!({
        "type": "object",
        "properties": {
            "summary": {"type": "string"},
            "count": {"type": "integer"},
            "kind": {"enum": ["bug", "smell"]},
            "findings": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "file": {"type": "string"},
                        "line": {"type": "integer"},
                        "note": {"type": ["string", "null"]}
                    },
                    "required": ["file", "line"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["summary", "findings"]
    })
}

#[test]
fn a_value_that_is_what_the_schema_says_fits() {
    let value = json!({
        "summary": "two",
        "count": 2.0,
        "kind": "bug",
        "findings": [
            {"file": "a.rs", "line": 3, "note": null},
            {"file": "b.rs", "line": 9}
        ],
        "extra": "another field is fine where the schema does not forbid it"
    });
    assert_eq!(fit_value(&findings(), &value), Ok(()));
}

#[test]
fn what_is_wrong_is_said_by_where_it_is() {
    let wrong = |value: Value| fit_value(&findings(), &value).unwrap_err();
    assert_eq!(wrong(json!([])), "the value is [], not object");
    assert_eq!(wrong(json!({"summary": "s"})), "missing `findings`");
    assert_eq!(
        wrong(json!({"summary": "s", "findings": [{"file": "a"}]})),
        "missing `findings[0].line`"
    );
    assert_eq!(
        wrong(json!({"summary": "s", "findings": [{"file": "a", "line": "3"}]})),
        "`findings[0].line` is \"3\", not integer",
        "strict: a number as text is text"
    );
    assert_eq!(
        wrong(json!({"summary": "s", "findings": [], "count": 2.5})),
        "`count` is 2.5, not integer"
    );
    assert_eq!(
        wrong(json!({"summary": null, "findings": []})),
        "`summary` is null, not string",
        "strict: null only where the schema takes it"
    );
    assert_eq!(
        wrong(json!({"summary": "s", "findings": [], "kind": "nit"})),
        "`kind` is \"nit\", not one of \"bug\", \"smell\""
    );
    assert_eq!(
        wrong(json!({"summary": "s", "findings": [{"file": "a", "line": 1, "x": 1}]})),
        "no field `findings[0].x`"
    );
}

#[test]
fn references_alternatives_and_parts_are_followed() {
    let schema = json!({
        "$defs": {"id": {"type": "integer"}},
        "type": "object",
        "properties": {
            "id": {"$ref": "#/$defs/id"},
            "tag": {"anyOf": [{"type": "string"}, {"type": "null"}]},
            "both": {"allOf": [{"type": "object", "required": ["a"]}, {"required": ["b"]}]},
            "pair": {"type": "array", "items": [{"type": "string"}, {"type": "number"}]},
            "rest": {"type": "object", "additionalProperties": {"type": "boolean"}}
        }
    });
    let fits = |value: Value| fit_value(&schema, &value);
    assert_eq!(
        fits(json!({"id": 1, "tag": null, "both": {"a": 1, "b": 2}})),
        Ok(())
    );
    assert_eq!(
        fits(json!({"id": "1"})).unwrap_err(),
        "`id` is \"1\", not integer"
    );
    assert_eq!(
        fits(json!({"tag": 3})).unwrap_err(),
        "`tag` is 3, which fits none of its alternatives"
    );
    assert_eq!(
        fits(json!({"both": {"a": 1}})).unwrap_err(),
        "missing `both.b`"
    );
    assert_eq!(fits(json!({"pair": ["a", 1]})), Ok(()));
    assert_eq!(
        fits(json!({"pair": [1, 1]})).unwrap_err(),
        "`pair[0]` is 1, not string"
    );
    assert_eq!(
        fits(json!({"rest": {"x": true, "y": 1}})).unwrap_err(),
        "`rest.y` is 1, not boolean"
    );
}

#[test]
fn a_long_value_is_quoted_cut() {
    let schema = json!({"type": "object", "properties": {"n": {"type": "number"}}});
    let long = "x".repeat(200);
    let said = fit_value(&schema, &json!({ "n": long })).unwrap_err();
    assert!(said.starts_with("`n` is \"xxx"), "{said}");
    assert!(
        said.contains('…') && said.ends_with(", not number"),
        "{said}"
    );
    assert!(said.chars().count() < 100, "{said}");
}

/// A schema with a cycle of references, or alternatives that multiply,
/// stops being judged past its budget: it never hangs.
#[test]
fn a_schema_that_refers_to_itself_ends() {
    let schema = json!({
        "$defs": {"node": {"anyOf": [{"$ref": "#/$defs/node"}, {"$ref": "#/$defs/node"}]}},
        "$ref": "#/$defs/node"
    });
    assert_eq!(fit_value(&schema, &json!(1)), Ok(()));
}

/// `patternProperties` is not judged, so a field it may name is not judged
/// either: `additionalProperties` holds only where there are no patterns.
#[test]
fn a_field_a_pattern_may_name_is_not_refused() {
    let schema = json!({
        "type": "object",
        "patternProperties": {"^src/": {"type": "integer"}},
        "additionalProperties": false
    });
    assert_eq!(fit_value(&schema, &json!({"src/a.rs": 3})), Ok(()));
}

/// Each place in the value follows its own references: a recursive schema
/// judges a leaf however deep it lies.
#[test]
fn a_deep_leaf_of_a_recursive_schema_is_judged() {
    let schema = json!({
        "$defs": {"node": {
            "type": "object",
            "properties": {
                "v": {"type": "integer"},
                "kids": {"type": "array", "items": {"$ref": "#/$defs/node"}}
            }
        }},
        "$ref": "#/$defs/node"
    });
    let mut tree = json!({"v": "leaf"});
    for _ in 0..12 {
        tree = json!({"v": 1, "kids": [tree]});
    }
    assert!(
        fit_value(&schema, &tree).is_err(),
        "the wrong leaf is found"
    );
}

/// A long answer is judged to its end: an item of thousands is checked.
#[test]
fn every_item_of_a_long_answer_is_judged() {
    let schema = json!({
        "type": "array",
        "items": {
            "type": "object",
            "properties": {"a": {"type": "string"}, "b": {"type": "string"}, "c": {"type": "integer"}}
        }
    });
    let mut items = vec![json!({"a": "x", "b": "y", "c": 1}); 3_000];
    items.push(json!({"a": "x", "b": "y", "c": "one"}));
    let said = fit_value(&schema, &Value::Array(items)).unwrap_err();
    assert!(said.contains("[3000]"), "{said}");
}

/// A schema that refers to itself through a chain of parts and through a
/// field, and a value nested the same way: each field follows references
/// of its own, so the check went as deep as the two multiplied. It is
/// judged no deeper than [`VALUE_DEPTH`](super::VALUE_DEPTH) nested schemas,
/// the rest passing, so it ends on the stack of a runtime's worker thread
/// (2 MiB), where it once overflowed and took the process down.
#[test]
fn a_value_nested_through_a_schema_that_refers_to_itself_ends_on_a_small_stack() {
    for chain in ["allOf", "anyOf"] {
        let mut part = json!({"$ref": "#"});
        for _ in 0..10 {
            part = json!({ chain: [part] });
        }
        let schema = json!({ chain: [part], "properties": {"a": {"$ref": "#"}} });
        // Read back as a program's schema and a subagent's answer are.
        let schema: Value = serde_json::from_str(&schema.to_string()).unwrap();
        let text = format!("{}1{}", "{\"a\":".repeat(60), "}".repeat(60));
        let value: Value = serde_json::from_str(&text).unwrap();
        let judged = std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(move || fit_value(&schema, &value))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(judged, Ok(()), "{chain}");
    }
}

/// An `enum` miss names its first members only, as a value is quoted cut,
/// and an `anyOf` builds no message for an alternative that fails: a long
/// `enum` beside a type, over an answer of many items, is judged quickly.
#[test]
fn a_long_enum_is_told_cut_and_judged_quickly() {
    let allowed: Vec<Value> = (0..10_000).map(|i| json!(format!("member-{i}"))).collect();
    let said = fit_value(&json!({ "enum": allowed }), &json!("x")).unwrap_err();
    assert!(said.chars().count() < 300, "{said}");
    assert!(
        said.starts_with("the value is \"x\", not one of \"member-0\", "),
        "{said}"
    );
    assert!(said.ends_with(" and 9992 more"), "{said}");
    let schema = json!({
        "type": "array",
        "items": {"anyOf": [{ "enum": allowed }, {"type": "integer"}]}
    });
    let answer = Value::Array(vec![json!(1); 60_000]);
    let started = std::time::Instant::now();
    assert_eq!(fit_value(&schema, &answer), Ok(()));
    let took = started.elapsed();
    // About 45ms alone in a debug build. The bound is wide on purpose: under a
    // full parallel `cargo test --workspace` on a loaded machine it took over
    // 500ms. A message built per failing alternative is far above it.
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
}

/// The input reading is lenient where the value reading is strict.
#[test]
fn the_input_reading_is_the_lenient_one() {
    let schema = json!({"type": "object", "properties": {"n": {"type": "integer"}}});
    let input = json!({"n": "3"}).as_object().cloned().unwrap();
    assert_eq!(fit_input(&schema, &input), Ok(()));
    assert!(fit_value(&schema, &json!({"n": "3"})).is_err());
}
