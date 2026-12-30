//! Claude's tool schemas restricted to what the real haest tool accepts.

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use super::{mentions_any, mentions_missing};

pub(super) struct SchemaParts {
    pub(super) schema: Value,
    /// Claude properties this haest cannot honor; removed from the schema.
    pub(super) removed: Vec<String>,
    /// Haest properties Claude's schema does not have; kept out of guide
    /// lines so they are not advertised either.
    pub(super) extra: Vec<String>,
}

/// Claude fields whose semantics haest does not have, even where the real
/// tool happens to accept the key (Grep's `-n` is always on in content mode).
fn compat_unsupported(tool: &str, property: &str) -> bool {
    matches!(
        (tool, property),
        ("Grep", "-n")
            | ("Bash", "dangerouslyDisableSandbox")
            | ("Monitor", "ws")
            | ("SendMessage", "summary")
            | ("SendMessage", "notify_when_idle")
            | ("Agent", "effort")
            | ("Agent", "name")
            | ("Agent", "omit_context")
    )
}

/// Fields haest implements but keeps out of its own advertised schema, so
/// compat-off stays byte for byte what it was. Compat exposes them because
/// the execution path honors them.
fn compat_supported(tool: &str, property: &str) -> bool {
    matches!(
        (tool, property),
        ("Grep", "offset") | ("WebSearch", "allowed_domains") | ("WebSearch", "blocked_domains")
    )
}

/// Whether the actual tool's property description is the truthful one. Used
/// where Claude's describes behavior haest does not have (a provider:model
/// enum, a durable file, a 250-line default).
fn use_actual_description(tool: &str, property: &str) -> bool {
    matches!(
        (tool, property),
        ("Agent", "model")
            | ("Agent", "isolation")
            | ("Agent", "subagent_type")
            | ("Bash", "timeout")
            | ("Grep", "glob")
            | ("Grep", "head_limit")
            | ("CronCreate", "durable")
            | ("Monitor", "timeout_ms")
            | ("ScheduleWakeup", _)
    )
}

/// A property description haest has no actual description for, but Claude's
/// is wrong for this implementation.
fn property_override(tool: &str, property: &str) -> Option<&'static str> {
    match (tool, property) {
        ("Grep", "output_mode") => Some(
            "Output mode: \"content\" shows matching lines with line numbers (supports -A/-B/-C context and head_limit), \"files_with_matches\" shows file paths (default), or \"count\" shows matching lines per file.",
        ),
        _ => None,
    }
}

/// Claude's schema restricted to what the real tool accepts. Required is the
/// union of both required lists for the retained properties, so a field a
/// haest tool needs (Monitor's `command`) is still asked for.
pub(super) fn adapt_schema(
    tool: &str,
    claude: &Value,
    actual: &Value,
    present: &HashSet<String>,
) -> SchemaParts {
    let empty = Map::new();
    let claude_obj = claude.as_object().unwrap_or(&empty);
    let actual_obj = actual.as_object().unwrap_or(&empty);
    let actual_props = actual_obj
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let claude_props = claude_obj
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let claude_names: HashSet<String> = claude_props.keys().cloned().collect();
    let mut properties = claude_props.clone();
    // The actual tool's own fields, plus the fields compat exposes because
    // their execution path honors them. Everything else Claude offers would
    // be a no-op here.
    properties.retain(|name, _| {
        !compat_unsupported(tool, name)
            && (actual_props.contains_key(name) || compat_supported(tool, name))
    });
    // Claude's Agent has no run_in_background because its agents run in the
    // background by default. Compat restores haest's field, and
    // BackgroundAgent supplies its default.
    if tool == "Agent"
        && let Some(background) = actual_props.get("run_in_background")
    {
        properties.insert("run_in_background".into(), background.clone());
    }
    let retained: HashSet<String> = properties.keys().cloned().collect();
    let mut removed: Vec<String> = claude_names.difference(&retained).cloned().collect();
    removed.sort();
    let mut extra: Vec<String> = actual_props
        .keys()
        .filter(|name| !retained.contains(*name))
        .cloned()
        .collect();
    extra.sort();

    for (name, property) in &mut properties {
        if let Some(actual_property) = actual_props.get(name) {
            // Claude's enum may name values this haest rejects (Agent's
            // `remote`) or cannot list (model aliases). The actual schema is
            // the contract.
            match actual_property.get("enum") {
                Some(values) => property["enum"] = values.clone(),
                None => {
                    if let Some(object) = property.as_object_mut() {
                        object.remove("enum");
                    }
                }
            }
        }
        if let Some(text) = property_override(tool, name) {
            property["description"] = json!(text);
            continue;
        }
        let description = property
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let stale = mentions_missing(description, present) || mentions_any(description, &removed);
        if (stale || use_actual_description(tool, name))
            && let Some(actual_description) = actual_props
                .get(name)
                .and_then(|p| p.get("description"))
                .and_then(Value::as_str)
        {
            property["description"] = json!(actual_description);
        }
    }

    let mut required: Vec<String> = Vec::new();
    for source in [claude_obj, actual_obj] {
        let Some(names) = source.get("required").and_then(Value::as_array) else {
            continue;
        };
        for name in names.iter().filter_map(Value::as_str) {
            if retained.contains(name) && !required.iter().any(|r| r == name) {
                required.push(name.to_owned());
            }
        }
    }
    let mut out = claude_obj.clone();
    out.insert("properties".into(), Value::Object(properties));
    if required.is_empty() {
        out.remove("required");
    } else {
        out.insert("required".into(), json!(required));
    }
    SchemaParts {
        schema: Value::Object(out),
        removed,
        extra,
    }
}
