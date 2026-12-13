//! A tool call as the terminal names it: the tool, and the one input that
//! says what it does. A subagent's result line, the spinner and a call's
//! block ([`super::tool`]) all say it.

use std::borrow::Cow;

use haest::ToolCall;
use serde_json::Value;

use crate::place::Place;

/// `● Read src/a.rs (3 ms)`: a subagent's tool call's result, `✗` for one
/// that failed, as a block's header marks it ([`super::tool::mark`]).
pub(crate) fn result_line(call: &ToolCall, is_error: bool, duration_ms: u64) -> String {
    let mark = super::tool::mark(is_error);
    format!("{mark} {} ({duration_ms} ms)", call_summary(call, None))
}

/// `key`'s text in `call`'s input, when it holds more than blanks.
fn text<'a>(call: &'a ToolCall, key: &str) -> Option<&'a str> {
    (call.input.get(key)?.as_str()).filter(|s| !s.trim().is_empty())
}

/// The description and command of a call that says what its command does
/// (Bash's and Monitor's `description`): the description heads its block
/// ([`arg`]) and the command shows dimmed under it.
pub(super) fn described(call: &ToolCall) -> Option<(&str, &str)> {
    Some((text(call, "description")?, text(call, "command")?))
}

/// The one input that says what `call` does, as the model wrote it: the
/// description of a command that has one ([`described`]); else a
/// path, a command, a pattern; else its first text input; else nothing.
/// A path is named from `place` ([`Place::name`]) when it is known.
pub(super) fn arg<'a>(call: &'a ToolCall, place: Option<&Place>) -> Cow<'a, str> {
    if let Some((description, _)) = described(call) {
        return Cow::Borrowed(description);
    }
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
        .find_map(|k| Some((*k, call.input.get(*k)?.as_str()?)))
        .map(|(key, value)| match (key, place) {
            ("path" | "file_path", Some(place)) => place.name(value),
            _ => Cow::Borrowed(value),
        })
        .or_else(|| {
            call.input
                .values()
                .find_map(Value::as_str)
                .map(Cow::Borrowed)
        })
        .unwrap_or_default()
}

/// `Read src/a.rs`, `Bash cargo test`: the tool and the one input that
/// says what it did, a path named from `place` as [`arg`] names it.
pub(super) fn call_summary(call: &ToolCall, place: Option<&Place>) -> String {
    let arg: String = arg(call, place)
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

    use std::path::Path;

    use super::*;
    use crate::render::tests::call;

    #[test]
    fn a_summary_picks_the_input_that_says_what_happened() {
        assert_eq!(
            call_summary(
                &call("Bash", json!({"timeout": 5, "command": "ls -la\nrm x"})),
                None
            ),
            "Bash ls -la"
        );
        assert_eq!(call_summary(&call("Thing", json!({"n": 1})), None), "Thing");
        let place = Place::of("/home/j/work".into(), Path::new("/home/j"));
        let read = |path: &str| call("Read", json!({ "file_path": path }));
        assert_eq!(
            call_summary(&read("/home/j/work/src/a.rs"), Some(&place)),
            "Read src/a.rs"
        );
        assert_eq!(
            call_summary(&read("/home/j/b.rs"), Some(&place)),
            "Read ~/b.rs"
        );
        assert_eq!(
            call_summary(&read("/home/j/b.rs"), None),
            "Read /home/j/b.rs"
        );
    }

    /// T165: the spinner and a subagent's line name what a described
    /// command does, not the command.
    #[test]
    fn a_described_command_is_summed_up_by_its_description() {
        let bash = json!({"command": "cargo test", "description": "Run the tests"});
        assert_eq!(
            call_summary(&call("Bash", bash), None),
            "Bash Run the tests"
        );
    }
}
