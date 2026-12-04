//! A tool call as the terminal names it: the tool, and the one input that
//! says what it does. A subagent's result line, the spinner and a call's
//! block ([`super::tool`]) all say it.

use haest::ToolCall;
use serde_json::Value;

/// `- Read src/a.rs (3 ms)`: a subagent's tool call's result, `x` for one
/// that failed.
pub(crate) fn result_line(call: &ToolCall, is_error: bool, duration_ms: u64) -> String {
    let mark = if is_error { "x" } else { "-" };
    format!("{mark} {} ({duration_ms} ms)", call_summary(call))
}

/// The one input that says what `call` does, as the model wrote it: a
/// path, a command, a pattern; else its first text input; else nothing.
pub(super) fn arg(call: &ToolCall) -> &str {
    const KEYS: [&str; 7] = [
        "path",
        "file_path",
        "command",
        "pattern",
        "url",
        "query",
        "description",
    ];
    KEYS.iter()
        .find_map(|k| call.input.get(*k).and_then(Value::as_str))
        .or_else(|| call.input.values().find_map(Value::as_str))
        .unwrap_or("")
}

/// `Read src/a.rs`, `Bash cargo test`: the tool and the one input that says what it did.
pub(super) fn call_summary(call: &ToolCall) -> String {
    let arg: String = arg(call)
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(80)
        .collect();
    if arg.is_empty() {
        call.name.clone()
    } else {
        format!("{} {arg}", call.name)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::render::tests::call;

    #[test]
    fn a_summary_picks_the_input_that_says_what_happened() {
        assert_eq!(
            call_summary(&call(
                "Bash",
                json!({"timeout": 5, "command": "ls -la\nrm x"})
            )),
            "Bash ls -la"
        );
        assert_eq!(call_summary(&call("Thing", json!({"n": 1}))), "Thing");
    }
}
