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
