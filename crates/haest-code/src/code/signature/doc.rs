//! A field's words in a signature: its description inline, or its doc
//! comment with every constraint it sets.

use serde_json::Value;

/// The longest field description a one-line signature carries inline.
const INLINE_DOC: usize = 40;

/// A description as one line of a comment.
fn one_line(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("*/", "*\\/")
}

fn description(prop: &Value) -> Option<String> {
    let d = prop.get("description")?.as_str()?;
    let d = one_line(d);
    (!d.is_empty()).then_some(d)
}

/// A field's description when it is short enough to ride inline.
pub(super) fn inline_doc(prop: &Value) -> Option<String> {
    description(prop).filter(|d| d.chars().count() <= INLINE_DOC)
}

/// A field's doc comment: its description, then each constraint it sets.
pub(super) fn field_doc(prop: &Value) -> Option<String> {
    let mut parts: Vec<String> = description(prop).into_iter().collect();
    let said = |key: &str| prop.get(key).map(|v| one_line(&v.to_string()));
    let constraints = [
        ("default", "Default:"),
        ("minimum", "Min"),
        ("maximum", "Max"),
        ("exclusiveMinimum", "Above"),
        ("exclusiveMaximum", "Below"),
        ("minLength", "Min length"),
        ("maxLength", "Max length"),
        ("minItems", "Min items"),
        ("maxItems", "Max items"),
        ("format", "Format:"),
    ];
    for (k, label) in constraints {
        if let Some(v) = said(k) {
            parts.push(format!("{label} {v}."));
        }
    }
    if let Some(p) = prop.get("pattern").and_then(Value::as_str) {
        parts.push(format!("Pattern: /{}/.", one_line(p)));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}
