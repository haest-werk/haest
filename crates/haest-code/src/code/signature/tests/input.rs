//! Whether an input fits is asked of a schema a server wrote: the answer
//! comes in bounded time, and where the schema is past judging the tool is
//! left to judge.

use std::{sync::mpsc, thread, time::Duration};

use serde_json::{Map, Value, json};

use super::{shape, wrong::map};

/// Seven definitions, each an `anyOf` of sixteen references to the next,
/// are 2 KB, and asking whether the last (a string) takes null down every
/// path is 16^7 schemas: the question stops at a number of schemas, and a
/// field it could not judge is the tool's to judge.
#[test]
fn a_schema_that_fans_out_through_its_references_is_answered_at_once() {
    let levels = 7;
    let mut defs = Map::new();
    for i in 0..levels {
        let next = json!({"$ref": format!("#/$defs/A{}", i + 1)});
        defs.insert(format!("A{i}"), json!({"anyOf": vec![next; 16]}));
    }
    defs.insert(format!("A{levels}"), json!({"type": "string"}));
    let params = json!({
        "type": "object",
        "$defs": Value::Object(defs),
        "properties": {"x": {"$ref": "#/$defs/A0"}},
        "required": ["x"]
    });
    assert!(params.to_string().len() < 3_000);
    let s = shape("mcp__s__t", "", params, None);
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || tx.send(s.fit(&map(json!({"x": null})))));
    let fit = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("an answer within seconds");
    assert_eq!(fit, Ok(()));
}

/// The ways a schema says a field may be null that go through a reference:
/// `nullable` beside it (OpenAPI), and an `allOf` around it (how a
/// generator hangs a description on a shared type). Null is still no value
/// where a part of the `allOf`, or the field's own type, takes none.
#[test]
fn null_is_a_value_for_a_nullable_reference_and_an_all_of_whose_every_part_takes_it() {
    let params = json!({
        "type": "object",
        "$defs": {"Str": {"type": "string"}, "Opt": {"type": ["string", "null"]}},
        "properties": {
            "marked": {"$ref": "#/$defs/Str", "nullable": true},
            "wrapped": {"allOf": [{"$ref": "#/$defs/Opt"}]},
            "plain": {"$ref": "#/$defs/Str"},
            "mixed": {"allOf": [{"$ref": "#/$defs/Opt"}, {"$ref": "#/$defs/Str"}]},
            "typed": {"type": "object", "allOf": [{"required": ["a"]}]}
        },
        "required": ["marked", "wrapped", "plain", "mixed", "typed"]
    });
    let s = shape("mcp__s__t", "", params, None);
    let given = |null: &str| {
        let mut input =
            json!({"marked": "m", "wrapped": "w", "plain": "p", "mixed": "x", "typed": {"a": 1}});
        input[null] = Value::Null;
        s.fit(&map(input))
    };
    for takes_null in ["marked", "wrapped"] {
        assert_eq!(given(takes_null), Ok(()), "{takes_null}");
    }
    for takes_none in ["plain", "mixed", "typed"] {
        let why = given(takes_none).expect_err(takes_none);
        assert!(why.contains(takes_none), "{why}");
    }
}

/// A program sends `1` for the `1.0` a schema lists (JavaScript has one
/// number), and a number as text passes the type check: the `enum` check
/// reads a number as the type check does, by its value.
#[test]
fn an_enum_of_numbers_is_compared_by_value() {
    let params = json!({
        "type": "object",
        "properties": {
            "speed": {"type": "number", "enum": [0.5, 1.0, 2.0]},
            "level": {"type": "integer", "enum": [1, 2, 3]},
            "mode": {"type": "string", "enum": ["1", "fast"]}
        }
    });
    let s = shape("mcp__s__play", "", params, None);
    for fits in [
        json!({"speed": 1}),
        json!({"speed": 0.5}),
        json!({"speed": "2"}),
        json!({"level": 2.0}),
        json!({"level": "2"}),
        json!({"level": " 3 "}),
        json!({"mode": "1"}),
    ] {
        assert_eq!(s.fit(&map(fits.clone())), Ok(()), "{fits}");
    }
    for (wrong, names) in [
        (json!({"speed": 3}), "speed"),
        (json!({"speed": "0.25"}), "speed"),
        (json!({"level": "4"}), "level"),
        (json!({"level": "two"}), "level"),
        (json!({"mode": 1}), "mode"),
        (json!({"mode": "slow"}), "mode"),
    ] {
        let why = s.fit(&map(wrong.clone())).expect_err(&wrong.to_string());
        assert!(why.contains(names), "{wrong}: {why}");
    }
}
