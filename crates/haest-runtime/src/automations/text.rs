//! What the model and the human read about rules.

use haest_automations::{Notice, StepRun};
use serde_json::Value;

/// The most of an event and the steps' outputs a prompt carries, in
/// characters.
pub(super) const MAX_DATA: usize = 4000;

/// `text`, its first `most` characters.
pub(super) fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        None => text.to_string(),
        Some((at, _)) => {
            let more = text[at..].chars().count();
            format!("{} [cut here: {more} more characters]", &text[..at])
        }
    }
}

/// A value as a person reads it: a text without its quotes.
pub(super) fn plain(value: &Value) -> String {
    (value.as_str()).map_or_else(|| value.to_string(), str::to_string)
}

/// What an `agent` step's subagent is told; `about` is the rule's
/// `description`.
pub(super) fn brief(step: &StepRun, about: Option<&str>) -> String {
    let about = about.map_or_else(String::new, |about| format!("What it is for: {about}\n\n"));
    format!(
        "[The automation {} started you: run {}, by its `{}` trigger. Your answer goes to the rule's next steps.]\n\n{about}{}{}",
        step.rule,
        step.run,
        plain(&step.input["event"]["trigger"]),
        plain(&step.with["prompt"]),
        step.quoted(MAX_DATA),
    )
}

/// The message a `prompt` step wakes main with; `about` is the rule's
/// `description`. Its first line is what the human sees as it arrives.
pub(super) fn fired(step: &StepRun, about: Option<&str>) -> String {
    let (rule, run) = (&step.rule, step.run);
    let event = &step.input["event"];
    let trigger = plain(&event["trigger"]);
    let many = match event["count"].as_u64() {
        Some(count) if count > 1 => format!(", {count} events made one"),
        _ => String::new(),
    };
    let about = about.map_or_else(String::new, |about| format!("What it is for: {about}\n\n"));
    let data = step.quoted(MAX_DATA);
    format!(
        "[Automation {rule} fired: run {run}, by its `{trigger}` trigger{many}. This is the prompt of a rule armed in this conversation, not a new message from the user. Keep your reply to one line unless something changed or needs doing. The rule stays armed: end it with AutomationUpdate (name \"{rule}\", status \"deleted\") once its job is done or the user asks.]\n\n{about}{}{data}",
        plain(&step.with["prompt"]),
    )
}

/// What the human is told of a rule in trouble.
pub(super) fn notice(rule: &str, notice: &Notice) -> String {
    format!("Automation {rule} {notice}. /automations log {rule} says more.")
}
