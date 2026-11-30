//! The small parts a type is written from: a property's name, a literal,
//! a union, the order fields come in.

use serde_json::{Map, Value};

/// The properties, the required ones first in `required`'s order, then the
/// rest by name: the same order whether or not the JSON map keeps its keys'.
pub(super) fn ordered<'a>(
    props: &'a Map<String, Value>,
    required: &[&str],
) -> Vec<(&'a str, &'a Value)> {
    let mut out: Vec<(&str, &Value)> = required
        .iter()
        .filter_map(|r| props.get_key_value(*r).map(|(k, v)| (k.as_str(), v)))
        .collect();
    let mut rest: Vec<(&str, &Value)> = props
        .iter()
        .map(|(k, v)| (k.as_str(), v))
        .filter(|(k, _)| !required.contains(k))
        .collect();
    rest.sort_by_key(|(k, _)| *k);
    out.extend(rest);
    out
}

/// Whether `name` is a JavaScript identifier (the ASCII ones): what may
/// follow a dot, as a property or as `tools.Name`.
pub(in super::super) fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// A property name as TypeScript writes it: bare when it is an identifier.
pub(super) fn key(name: &str) -> String {
    if is_identifier(name) {
        name.into()
    } else {
        literal(&Value::from(name))
    }
}

pub(super) fn literal(v: &Value) -> String {
    v.to_string()
}

/// The distinct parts as one union; none is `unknown`.
pub(super) fn union(parts: Vec<String>) -> String {
    let mut seen: Vec<String> = Vec::new();
    for p in parts {
        if !seen.contains(&p) {
            seen.push(p);
        }
    }
    if seen.is_empty() {
        "unknown".into()
    } else {
        seen.join(" | ")
    }
}

/// `t` in parentheses when a `|` or `&` joins it at its top level, so `[]`
/// or `&` after it binds to the whole.
pub(super) fn grouped(t: String) -> String {
    let mut depth = 0i32;
    let mut quoted = false;
    let mut escaped = false;
    for c in t.chars() {
        if quoted {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => quoted = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            '{' | '[' | '(' | '<' => depth += 1,
            '}' | ']' | ')' | '>' => depth -= 1,
            '|' | '&' if depth == 0 => return format!("({t})"),
            _ => {}
        }
    }
    t
}
