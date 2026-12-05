//! One line for a tool call's card: what the call does.

use haest::mods::approval_preview;
use serde_json::{Map, Value};

/// One line that says what a call does: a shell command whole, a path, or
/// the input as compact JSON. It is [`approval_preview`], escaped and its
/// padding counted before it is made one line and cut, so a carriage
/// return or a tab shows as what it is rather than as a space, and no
/// padding pushes the rest past the cut: on a call that waits for approval
/// this is the command the human allows, the same card before and after
/// the answer.
pub fn input_preview(tool: &str, input: &Map<String, Value>) -> String {
    const KEYS: [&str; 8] = [
        "command",
        "file_path",
        "path",
        "pattern",
        "url",
        "query",
        "description",
        "prompt",
    ];
    let lower = tool.to_ascii_lowercase();
    let first = if lower == "bash" || lower == "shell" {
        input.get("command").and_then(Value::as_str)
    } else {
        KEYS.iter()
            .find_map(|k| input.get(*k).and_then(Value::as_str))
    };
    let line = match first {
        Some(s) => s.to_string(),
        None if input.is_empty() => String::new(),
        None => Value::Object(input.clone()).to_string(),
    };
    one_line(&approval_preview(&line), 240)
}

/// `text` on one line, at most `max` chars, an ellipsis when cut.
pub fn one_line(text: &str, max: usize) -> String {
    let flat: String = text
        .chars()
        .map(|c| {
            if c == '\n' || c == '\r' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let flat = flat.trim();
    if flat.chars().count() <= max {
        return flat.to_string();
    }
    let mut cut: String = flat.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}
