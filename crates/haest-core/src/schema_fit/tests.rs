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

/// The input reading is lenient where the value reading is strict.
#[test]
fn the_input_reading_is_the_lenient_one() {
    let schema = json!({"type": "object", "properties": {"n": {"type": "integer"}}});
    let input = json!({"n": "3"}).as_object().cloned().unwrap();
    assert_eq!(fit_input(&schema, &input), Ok(()));
    assert!(fit_value(&schema, &json!({"n": "3"})).is_err());
}
