//! A schema that names its own properties beside `allOf` / `anyOf` /
//! `oneOf` (a base it extends, "one of these two is required"): the
//! signature shows them all, and a field a combinator may name is not
//! refused.

use haest_core::tool::JsonMap;
use serde_json::{Value, json};

use super::{field, shape, sig};

fn map(v: Value) -> JsonMap {
    v.as_object().cloned().unwrap_or_default()
}

#[test]
fn own_properties_beside_an_all_of_are_both_in_the_signature_and_both_fit() {
    let params = json!({
        "type": "object",
        "properties": {"a": {"type": "string"}},
        "allOf": [{"$ref": "#/$defs/Base"}],
        "$defs": {"Base": {"type": "object", "properties": {"b": {"type": "number"}}}}
    });
    let s = shape("Flat", "", params, None);
    let line = sig(&s);
    assert!(
        line.contains("a?: string") && line.contains("b?: number"),
        "{line}"
    );
    let decl = s.declaration();
    assert!(
        decl.contains("a?: string") && decl.contains("b?: number"),
        "{decl}"
    );
    for fits in [
        json!({"a": "x"}),
        json!({"b": 1}),
        json!({"a": "x", "b": 1}),
    ] {
        assert_eq!(s.fit(&map(fits.clone())), Ok(()), "{fits}");
    }
    // What its own properties say is still checked.
    assert!(s.fit(&map(json!({"a": 7}))).is_err());
}

#[test]
fn an_any_of_that_only_says_which_field_is_required_leaves_the_fields_in_the_signature() {
    let params = json!({
        "type": "object",
        "properties": {"id": {"type": "string"}, "name": {"type": "string"}},
        "anyOf": [{"required": ["id"]}, {"required": ["name"]}]
    });
    let s = shape("Either", "", params, None);
    for text in [sig(&s), s.declaration()] {
        assert_eq!(field(&text, "id"), "string", "{text}");
        assert_eq!(field(&text, "name"), "string", "{text}");
    }
    assert_eq!(s.fit(&map(json!({"name": "n"}))), Ok(()));
}

#[test]
fn a_nested_object_with_its_own_properties_and_alternatives_shows_both() {
    let params = json!({
        "type": "object",
        "properties": {
            "where": {
                "type": "object",
                "properties": {"limit": {"type": "number"}},
                "oneOf": [
                    {"type": "object", "properties": {"path": {"type": "string"}}},
                    {"type": "object", "properties": {"url": {"type": "string"}}}
                ]
            }
        }
    });
    let line = sig(&shape("Fetch", "", params, None));
    for part in ["limit?: number", "path?: string", "url?: string"] {
        assert!(line.contains(part), "{part} not in {line}");
    }
}

/// With no properties of its own, a schema is its alternatives, as it was;
/// and what a reference at the top names is not for `fit` to refuse.
#[test]
fn alternatives_alone_read_as_a_union_and_a_schema_behind_a_reference_refuses_no_field() {
    let either = json!({"oneOf": [
        {"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]},
        {"type": "object", "properties": {"url": {"type": "string"}}, "required": ["url"]}
    ]});
    let s = shape("Open", "", either, None);
    let line = sig(&s);
    assert_eq!(field(&line, "path"), "string");
    assert_eq!(field(&line, "url"), "string");
    // Two objects, either of them: not one with both fields.
    let args = field(&line, "args");
    assert!(args.contains(" | ") && !args.contains(';'), "{line}");
    assert_eq!(s.fit(&map(json!({"url": "u"}))), Ok(()));
    let referred = json!({
        "$ref": "#/$defs/In",
        "properties": {"a": {"type": "string"}},
        "$defs": {"In": {"type": "object", "properties": {"b": {"type": "string"}}}}
    });
    let s = shape("Ref", "", referred, None);
    assert_eq!(s.fit(&map(json!({"b": "x"}))), Ok(()));
}
