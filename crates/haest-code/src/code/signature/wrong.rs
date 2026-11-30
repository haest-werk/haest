//! What a program is told when it calls wrong: an input that does not fit
//! the tool's schema, a name no tool has, a tool called as a global. Each
//! answer carries the signature line that is right.

use haest_core::tool::JsonMap;
use serde_json::Value;

use super::{Shape, Shapes};

/// The most signature lines an unknown name is answered with.
const SUGGESTIONS: usize = 3;

impl Shape {
    /// Whether `input` fits the tool's input schema, as far as the top
    /// level says: every required field there, no field it does not name
    /// (unless it takes any), each value one of its `enum` and of its
    /// `type` (a number or a flag as text passes; `null` is left out).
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
        let missing: Vec<&str> = required
            .iter()
            .filter_map(Value::as_str)
            .filter(|r| input.get(*r).is_none_or(Value::is_null))
            .collect();
        if !missing.is_empty() {
            return Err(format!("{}: missing {}", self.name, listed(&missing)));
        }
        let open = matches!(
            self.parameters.get("additionalProperties"),
            Some(Value::Bool(true) | Value::Object(_))
        );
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
                && !allowed.contains(value)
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

/// `a`, or `a`, `b`.
fn listed(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    quoted.join(", ")
}

impl Shapes {
    /// Why `name` cannot be called from this run: a real tool outside what
    /// the host lets Code call is told so; any other name is unknown, with
    /// the nearest callable tools' signatures, or every callable name when
    /// none is near.
    pub(crate) fn refuse(&self, name: &str) -> String {
        if self.others.iter().any(|o| o == name) {
            return format!(
                "\"{name}\" cannot be called from Code. Callable: {}. Call it as a normal tool instead.",
                self.names().join(", ")
            );
        }
        let mut near: Vec<(usize, &Shape)> = self
            .list
            .iter()
            .filter_map(|s| closeness(name, &s.name).map(|c| (c, s)))
            .collect();
        near.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
        if near.is_empty() {
            return format!(
                "Unknown tool {name}. Callable: {}.",
                self.names().join(", ")
            );
        }
        let lines: Vec<String> = near
            .iter()
            .take(SUGGESTIONS)
            .map(|(_, s)| s.line())
            .collect();
        format!("Unknown tool {name}. Did you mean:\n{}", lines.join("\n"))
    }

    /// An uncaught `ReferenceError: X is not defined` for a callable tool's
    /// name, told how to call it: the program called `X(...)` as a global.
    /// None for any other error.
    pub(crate) fn not_defined(&self, error: &str) -> Option<String> {
        let rest = error.strip_prefix("ReferenceError: ")?;
        let (name, tail) = rest.split_once(" is not defined")?;
        let shape = self.get(name)?;
        Some(format!(
            "ReferenceError: {name} is not defined -- call it as await tools.{name}({{...}}){tail}\n{}",
            shape.line()
        ))
    }
}

/// How near `asked` is to the tool `name`, lower nearer; None when not near:
/// the same name in another case, one inside the other (an MCP tool asked by
/// its own part), or a few letters off.
fn closeness(asked: &str, name: &str) -> Option<usize> {
    let (a, n) = (asked.to_lowercase(), name.to_lowercase());
    if a == n {
        return Some(0);
    }
    if a.chars().count() >= 3 && (n.contains(&a) || a.contains(&n)) {
        return Some(1);
    }
    let tail = n.rsplit("__").next().unwrap_or(&n);
    let d = distance(&a, &n).min(distance(&a, tail));
    (d <= (a.chars().count() / 4).max(2)).then_some(1 + d)
}

/// Levenshtein distance, in characters.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(here + 1);
            prev = here;
        }
    }
    row[b.len()]
}
