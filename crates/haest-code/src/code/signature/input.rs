//! Whether a program's input fits a tool's schema, as far as its top level
//! says: what [`Shape::fit`] refuses never runs.

use haest_core::tool::JsonMap;
use serde_json::Value;

use super::Shape;

/// How many local `$ref`s in a row [`takes_null`] follows.
const REF_HOPS: usize = 8;
/// How many schemas [`takes_null`] looks at for one field: alternatives
/// that refer to each other multiply at every hop.
const NULL_VISITS: usize = 64;

impl Shape {
    /// Whether `input` fits the tool's input schema, as far as the top
    /// level says: every required field there (as `null` only where its
    /// schema takes null), no field it does not name (unless it takes any,
    /// or an `allOf` / `anyOf` / `oneOf` / `$ref` beside them may name more),
    /// each value one of its `enum` (a number by its value) and of its `type`
    /// (a number or a flag as text passes; `null` is left out).
    /// Err says what is wrong; the caller adds the signature.
    pub(crate) fn fit(&self, input: &JsonMap) -> Result<(), String> {
        let Some(props) = self.parameters.get("properties").and_then(Value::as_object) else {
            return Ok(());
        };
        let required = self
            .parameters
            .get("required")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        // Null is a value where the field's schema takes it; anywhere else
        // it is a field left out.
        let nullable =
            |name: &str| (props.get(name)).is_none_or(|p| takes_null(&self.parameters, p));
        let missing: Vec<&str> = required
            .iter()
            .filter_map(Value::as_str)
            .filter(|r| match input.get(*r) {
                None => true,
                Some(Value::Null) => !nullable(r),
                Some(_) => false,
            })
            .collect();
        if !missing.is_empty() {
            return Err(format!("{}: missing {}", self.name, listed(&missing)));
        }
        // A combinator or a reference beside the properties may name
        // fields of its own: which, only the tool can say.
        let open = matches!(
            self.parameters.get("additionalProperties"),
            Some(Value::Bool(true) | Value::Object(_))
        ) || ["allOf", "anyOf", "oneOf", "$ref"]
            .iter()
            .any(|k| self.parameters.get(*k).is_some());
        let unknown: Vec<&str> = input
            .keys()
            .map(String::as_str)
            .filter(|k| !props.contains_key(*k))
            .collect();
        if !open && !props.is_empty() && !unknown.is_empty() {
            return Err(format!("{}: no field {}", self.name, listed(&unknown)));
        }
        for (key, value) in input {
            let Some(prop) = props.get(key).filter(|_| !value.is_null()) else {
                continue;
            };
            if let Some(allowed) = prop.get("enum").and_then(Value::as_array)
                && !allowed.iter().any(|a| same(a, value))
            {
                let words: Vec<String> = allowed.iter().map(Value::to_string).collect();
                return Err(format!(
                    "{}: `{key}` is {value}, not one of {}",
                    self.name,
                    words.join(", ")
                ));
            }
            if let Some(want) = wrong_type(prop, value) {
                return Err(format!("{}: `{key}` is {value}, not {want}", self.name));
            }
        }
        Ok(())
    }
}

/// The type `value` should have been, when `prop` names one it is not.
/// `null` is a field left out, and a number or a flag written as text
/// passes, an empty one too: the tools read all of those.
fn wrong_type(prop: &Value, value: &Value) -> Option<String> {
    let types: Vec<&str> = match prop.get("type")? {
        Value::String(t) => vec![t.as_str()],
        Value::Array(ts) => ts.iter().filter_map(Value::as_str).collect(),
        _ => return None,
    };
    let fits = |t: &str| match (t, value) {
        (_, Value::Null)
        | ("string", Value::String(_))
        | ("number" | "integer", Value::Number(_))
        | ("boolean", Value::Bool(_))
        | ("array", Value::Array(_))
        | ("object", Value::Object(_)) => true,
        ("number" | "integer", Value::String(s)) => {
            s.trim().is_empty() || s.trim().parse::<f64>().is_ok()
        }
        ("boolean", Value::String(s)) => {
            matches!(s.trim().to_lowercase().as_str(), "" | "true" | "false")
        }
        _ => false,
    };
    (!types.is_empty() && !types.iter().any(|t| fits(t))).then(|| types.join(" or "))
}

/// Whether `value` is the `enum` member `allowed`. A number is compared by
/// its value, written as a number or as text, as [`wrong_type`] reads it: a
/// program has one number for `1` and `1.0`.
fn same(allowed: &Value, value: &Value) -> bool {
    match (allowed, value) {
        (Value::Number(a), Value::Number(v)) => a.as_f64() == v.as_f64(),
        (Value::Number(a), Value::String(s)) => s.trim().parse::<f64>().ok() == a.as_f64(),
        _ => allowed == value,
    }
}

/// `a`, or `a`, `b`.
fn listed(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    quoted.join(", ")
}

/// Whether `schema` (in the schema `root`) takes `null`: by its `nullable`
/// (beside a `$ref` too), `type`, `enum` or `const`, through a local
/// `$ref`, an `anyOf` / `oneOf` (one alternative does) or an `allOf` (every
/// part does), or because it names no type at all. A `$ref` that cannot be
/// followed is not judged, nor a schema past [`NULL_VISITS`]: the tool is.
fn takes_null(root: &Value, schema: &Value) -> bool {
    let mut visits = NULL_VISITS;
    null_fits(root, schema, REF_HOPS, &mut visits)
}

/// [`takes_null`] of one schema, `hops` references and `visits` schemas
/// still to spend.
fn null_fits(root: &Value, schema: &Value, hops: usize, visits: &mut usize) -> bool {
    let Value::Object(m) = schema else {
        return true;
    };
    if *visits == 0 {
        return true;
    }
    *visits -= 1;
    // Beside a reference too: it is the reference's schema made nullable.
    if m.get("nullable") == Some(&Value::Bool(true)) {
        return true;
    }
    if let Some(r) = m.get("$ref").and_then(Value::as_str) {
        let target = r.strip_prefix('#').and_then(|p| root.pointer(p));
        return match target {
            Some(target) if hops > 0 => null_fits(root, target, hops - 1, visits),
            _ => true,
        };
    }
    if let Some(c) = m.get("const") {
        return c.is_null();
    }
    if let Some(Value::Array(allowed)) = m.get("enum") {
        return allowed.contains(&Value::Null);
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(Value::Array(alts)) = m.get(key) {
            return alts.iter().any(|a| null_fits(root, a, hops, visits));
        }
    }
    match m.get("type") {
        Some(Value::String(t)) => t == "null",
        Some(Value::Array(types)) => types.iter().any(|t| t == "null"),
        // No type of its own: an object's or an array's keywords make it
        // one, and an `allOf` takes what every part of it takes.
        _ => {
            let shaped = ["properties", "items"].iter().any(|k| m.contains_key(*k));
            let parts = m.get("allOf").and_then(Value::as_array);
            !shaped
                && parts.is_none_or(|parts| parts.iter().all(|p| null_fits(root, p, hops, visits)))
        }
    }
}
