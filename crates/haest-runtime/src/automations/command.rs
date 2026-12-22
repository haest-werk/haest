//! `/automations`: list the rules, read one and its log, pause it, run it
//! by hand or again, end it.

use haest_automations::Rerun;

use super::{Automations, inputs, text};
use crate::{Runtime, Ui};

/// What `/automations` says of how it is used.
const USAGE: &str = "Usage: /automations (list), or with a name: show, log, pause, resume, run [input=value ...], rerun [all], stop; /automations stop all.";

/// `/automations <args>` on `rt`.
pub(crate) fn automations_command<U: Ui>(rt: &Runtime<U>, args: &str) {
    let hooks = rt.hooks();
    let Some(automations) = rt.automations.as_ref() else {
        return hooks.error(
            "Automations are off in this conversation: the `automations` setting (on in the claude and full profiles) turns them on.",
        );
    };
    let words: Vec<_> = args.split_whitespace().collect();
    let said = match words.as_slice() {
        [] | ["list"] => {
            let mut said = listed(automations);
            if let Some(loops) = rt.loops.as_ref().filter(|l| !l.list().is_empty()) {
                said += &format!("\n{}", crate::loops::listed(loops));
            }
            Ok(said)
        }
        ["stop", "all"] => Ok(format!(
            "Stopped {} automation(s).",
            automations.remove_all()
        )),
        ["show", name] => about(automations, name, 5),
        ["log", name] => about(automations, name, usize::MAX),
        ["pause", name] if automations.pause(name, true) => Ok(format!(
            "Automation {name} is paused: it hears nothing until /automations resume {name}."
        )),
        ["resume", name] if automations.pause(name, false) => {
            Ok(format!("Automation {name} goes on."))
        }
        ["stop", name] if automations.remove(name) => Ok(format!("Stopped automation {name}.")),
        ["pause" | "resume" | "stop", name] => Err(none(automations, name)),
        ["run", name, given @ ..] => match inputs(given) {
            None => Err(format!("An input is `name=value`. {USAGE}")),
            Some(given) => match automations.run(name, &given) {
                Ok(()) => Ok(format!("Automation {name} runs.")),
                Err(e) => Err(format!("Not run: {e}.")),
            },
        },
        ["rerun", name, all @ ..] if matches!(all, [] | ["all"]) => {
            let from = match all {
                [] => Rerun::Failed,
                _ => Rerun::All,
            };
            match automations.runner.rerun(name, from) {
                Ok(()) => Ok(format!("Automation {name} does its last run again.")),
                Err(e) => Err(format!("Not run: {e}.")),
            }
        }
        _ => Err(USAGE.to_string()),
    };
    match said {
        Ok(said) => hooks.info(&said),
        Err(why) => hooks.error(&why),
    }
}

fn none(automations: &Automations, name: &str) -> String {
    format!("No automation {name}. {}", listed(automations))
}

/// Every rule, a line each.
pub(super) fn listed(automations: &Automations) -> String {
    let rules = automations.list();
    if rules.is_empty() {
        return "No automations in this conversation.".into();
    }
    let now = automations.now();
    let lines: Vec<_> = (rules.iter())
        .map(|(rule, status)| {
            let about = rule
                .description()
                .map_or_else(String::new, |about| format!(": {}", text::cut(about, 100)));
            format!("- {} ({}){about}", rule.name(), status.at(now))
        })
        .collect();
    format!("Automations:\n{}", lines.join("\n"))
}

/// A rule, where it stands, and the last `lines` of its log. An `Err` says
/// there is none.
pub(super) fn about(automations: &Automations, name: &str, lines: usize) -> Result<String, String> {
    let (rule, status) = (automations.get(name)).ok_or_else(|| none(automations, name))?;
    let log = automations.log(name);
    let from = log.len().saturating_sub(lines);
    let log: Vec<_> = log[from..].iter().map(ToString::to_string).collect();
    let log = if log.is_empty() {
        "It heard nothing yet.".into()
    } else {
        log.join("\n")
    };
    Ok(format!(
        "{name}: {}\n\n{}\n{log}",
        status.at(automations.now()),
        rule.to_yaml(),
    ))
}
