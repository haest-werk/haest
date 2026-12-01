//! A schema's `type` names: JSON Schema has seven, and one it does not
//! have would fail every value [`fit_value`](super::fit_value) judges, so
//! a caller refuses the schema first ([`unknown_type`]).

use std::collections::HashSet;

use serde_json::Value;

/// The seven type names JSON Schema has.
pub const TYPE_NAMES: [&str; 7] = [
    "string", "number", "integer", "boolean", "object", "array", "null",
];

/// The keywords whose value is one schema.
const ONE: [&str; 11] = [
    "additionalProperties",
    "items",
    "additionalItems",
    "contains",
    "propertyNames",
    "not",
    "if",
    "then",
    "else",
    "unevaluatedProperties",
    "unevaluatedItems",
];
/// The keywords whose value is a list of schemas (`items` too, one per place).
const LIST: [&str; 5] = ["allOf", "anyOf", "oneOf", "prefixItems", "items"];
/// The keywords whose value names schemas.
const NAMED: [&str; 5] = [
    "properties",
    "patternProperties",
    "$defs",
    "definitions",
    "dependentSchemas",
];

/// A `type` that is none of [`TYPE_NAMES`], and where it is in the schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownType {
    /// The name as written (as JSON when it is not text).
    pub name: String,
    /// Where it is: a JSON pointer into the schema, "" for its top.
    pub at: String,
}

/// The first `type` in `schema`, at any depth, that is not one of
/// [`TYPE_NAMES`] (`int`, `OBJECT`, a number), or None. Only the places
/// that hold a schema are looked at: an `enum`, `const`, `default` or
/// `examples` is data, whatever its keys are. Where a local `$ref` points
/// is looked at too, wherever it is in the schema (as the check follows
/// it), once.
pub fn unknown_type(schema: &Value) -> Option<UnknownType> {
    let mut seen = HashSet::from([String::new()]);
    let mut todo = vec![(String::new(), schema)];
    let mut refs = Vec::new();
    while let Some((at, here)) = todo.pop() {
        if let Some(found) = walk(here, &at, &mut refs) {
            return Some(found);
        }
        for to in refs.drain(..) {
            if let Some(target) = schema.pointer(&to)
                && seen.insert(to.clone())
            {
                todo.push((to, target));
            }
        }
    }
    None
}

/// [`unknown_type`] of the schema at `at`, without following references:
/// each local one's pointer goes in `refs`.
fn walk(schema: &Value, at: &str, refs: &mut Vec<String>) -> Option<UnknownType> {
    let Value::Object(m) = schema else {
        return None;
    };
    let unknown = |t: &Value| match t {
        Value::String(name) if TYPE_NAMES.contains(&name.as_str()) => None,
        Value::String(name) => Some(name.clone()),
        other => Some(other.to_string()),
    };
    let name = match m.get("type") {
        Some(Value::Array(names)) => names.iter().find_map(unknown),
        Some(one) => unknown(one),
        None => None,
    };
    if let Some(name) = name {
        return Some(UnknownType {
            name,
            at: at.to_string(),
        });
    }
    if let Some(to) = (m.get("$ref").and_then(Value::as_str)).and_then(|r| r.strip_prefix('#')) {
        refs.push(to.to_string());
    }
    let one = ONE.iter().filter_map(|k| Some((*k, m.get(*k)?)));
    let list = LIST
        .iter()
        .filter_map(|k| Some((*k, m.get(*k)?.as_array()?)));
    let named = NAMED
        .iter()
        .filter_map(|k| Some((*k, m.get(*k)?.as_object()?)));
    let inner = (one.map(|(k, s)| (pointer(&[k]), s)))
        .chain(list.flat_map(|(k, ss)| {
            (ss.iter().enumerate()).map(move |(i, s)| (pointer(&[k, &i.to_string()]), s))
        }))
        .chain(named.flat_map(|(k, ss)| ss.iter().map(move |(n, s)| (pointer(&[k, n]), s))));
    for (here, schema) in inner {
        if let Some(found) = walk(schema, &format!("{at}{here}"), refs) {
            return Some(found);
        }
    }
    None
}

/// `parts` as a JSON pointer: `/properties/a~1b`.
fn pointer(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|p| format!("/{}", p.replace('~', "~0").replace('/', "~1")))
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn found(schema: &Value) -> Option<(String, String)> {
        unknown_type(schema).map(|u| (u.name, u.at))
    }

    #[test]
    fn a_type_json_schema_does_not_have_is_found_where_it_is() {
        let nested = json!({
            "type": "object",
            "properties": {"list": {"type": "array", "items": {"anyOf": [{"type": "string"}, {"type": "int"}]}}}
        });
        let at = "/properties/list/items/anyOf/1".to_string();
        assert_eq!(found(&nested), Some(("int".into(), at)));
        assert_eq!(
            found(&json!({"type": "OBJECT"})),
            Some(("OBJECT".into(), String::new()))
        );
        assert_eq!(
            found(&json!({"type": ["string", 3]})),
            Some(("3".into(), String::new()))
        );
        let defs = json!({"$defs": {"a/b": {"type": "float"}}});
        assert_eq!(found(&defs), Some(("float".into(), "/$defs/a~1b".into())));
    }

    /// A local `$ref` may point anywhere in the schema, as the check
    /// follows it: its target is looked at where it is, once.
    #[test]
    fn a_type_behind_a_reference_is_found_where_it_points() {
        let schema = json!({
            "type": "object",
            "properties": {"a": {"$ref": "#/components/schemas/Node"}},
            "components": {"schemas": {"Node": {"items": {"type": "int"}}}}
        });
        let at = "/components/schemas/Node/items".to_string();
        assert_eq!(found(&schema), Some(("int".into(), at)));
        // A cycle ends; a reference that points nowhere is not followed.
        let cycle = json!({"$ref": "#/x", "x": {"anyOf": [{"$ref": "#"}, {"$ref": "#/x"}]}});
        assert_eq!(found(&cycle), None);
        assert_eq!(found(&json!({"$ref": "#/nowhere"})), None);
    }

    #[test]
    fn data_in_a_schema_is_not_read_as_a_schema() {
        let schema = json!({
            "type": "object",
            "properties": {
                "type": {"type": "string"},
                "shape": {"const": {"type": "circle"}, "default": {"type": "square"}},
                "kind": {"enum": [{"type": "x"}], "examples": [{"type": "y"}]}
            }
        });
        assert_eq!(found(&schema), None);
        assert_eq!(found(&json!({"type": ["integer", "null"]})), None);
        assert_eq!(found(&json!(true)), None);
    }
}
