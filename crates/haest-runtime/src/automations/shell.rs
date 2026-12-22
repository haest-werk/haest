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

/// What comes ahead of the command: into its directory, its `env` exported.
fn ahead(command: &Command) -> String {
    let mut line = String::new();
    if let Some(dir) = &command.script.working_directory {
        line += &format!("cd -- {} || exit\n", quoted(dir));
    }
    for (name, value) in &command.env {
        line += &format!("export {name}={}\n", quoted(value));
    }
    line
}

/// The command, in the shell it names.
fn run(command: &Command) -> Option<String> {
    let shell = command.script.shell.as_ref()?;
    Some(format!("{shell} -c {}", quoted(&command.script.run)))
}

/// `command` of a rule ([`Rule::commands`](haest_automations::Rule::commands))
/// as it is approved: [`line()`] without the input, everything in it that
/// decides what runs. One with no `env`, directory or shell is what the rule
/// says and nothing more, so the patterns of a hook and an allow-list fit it.
pub(super) fn judged(command: &Command) -> String {
    ahead(command) + &run(command).unwrap_or_else(|| command.script.run.clone())
}

/// `command` as it runs, its input a here-document.
pub(super) fn line(command: &Command) -> String {
    let braced = || format!("{{\n{}\n}}", command.script.run);
    let mut line = ahead(command) + &run(command).unwrap_or_else(braced);
    if let Some(input) = &command.input {
        let mut input = input.to_string();
        if input.len() > MAX_INPUT {
            input = serde_json::json!({ "too_large": input.len() }).to_string();
        }
        line += &format!(" <<'{END}'\n{input}\n{END}\n");
    }
    line
}
