//! A rule's command as one line for the workspace's shell, which takes no
//! environment and no input of its own.

use haest_automations::Command;

/// The most of the event and the steps' outputs a command gets on its
/// standard input. It is part of the command line there, which Linux caps
/// at 128 KB.
const MAX_INPUT: usize = 96 * 1024;

/// Ends the input. The input is one line of JSON, never this.
const END: &str = "HAEST_AUTOMATION_INPUT";

/// `word` in single quotes: the shell reads nothing in it.
fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// `command` with its `env` exported and its input as a here-document.
pub(super) fn line(command: &Command) -> String {
    let mut line = String::new();
    for (name, value) in &command.env {
        line += &format!("export {name}={}\n", quoted(value));
    }
    let run = match &command.script.shell {
        None => format!("{{\n{}\n}}", command.script.run),
        Some(shell) => format!("{shell} -c {}", quoted(&command.script.run)),
    };
    line += &run;
    if let Some(input) = &command.input {
        let mut input = input.to_string();
        if input.len() > MAX_INPUT {
            input = serde_json::json!({ "too_large": input.len() }).to_string();
        }
        line += &format!(" <<'{END}'\n{input}\n{END}\n");
    }
    line
}
