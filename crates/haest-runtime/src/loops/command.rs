//! `/loop`: start a loop, list them, stop them. A loop's first run is the
//! human's turn, sent now as Claude Code's `/loop` runs its prompt at once.

use super::{
    Cadence, LoopHub,
    interval::{Refused, parse},
    text,
};
use crate::{Runtime, Slash, Ui};

/// What `/loop` says of how it is used.
pub(crate) const LOOP_USAGE: &str = "Usage: /loop [interval] <prompt> (an interval such as 5m, 2h or \"every 20 minutes\" runs it on that cadence; none lets the model pace it), /loop (list), /loop stop <id|all>.";

/// `/loop <args>` on `rt`: what goes to the model, if anything.
pub(crate) fn loop_command<U: Ui>(rt: &Runtime<U>, args: &str) -> Slash {
    let Some(loops) = rt.loops.as_ref() else {
        rt.hooks().error(
            "Loops are off in this conversation: the `loops` setting (on in the claude and full profiles) turns them on.",
        );
        return Slash::Done;
    };
    let say = |text: &str| rt.hooks().info(text);
    let mut words = args.split_whitespace();
    match (words.next(), words.next(), words.next()) {
        (None, ..) => say(&listed(loops)),
        (Some("stop"), None, _) => rt.hooks().error(LOOP_USAGE),
        (Some("stop"), Some("all"), None) => {
            say(&format!("Stopped {} loop(s).", loops.stop_all()));
        }
        // `stop` and one word is the command (a typo is no new loop);
        // `/loop stop the server` is a prompt.
        (Some("stop"), Some(id), None) => match loops.stop(id) {
            Some(task) => say(&format!("Stopped loop {}.", task.id)),
            None => rt
                .hooks()
                .error(&format!("No loop {id}. {}", listed(loops))),
        },
        _ => return start(rt, loops, args),
    }
    Slash::Done
}

/// A new loop on `args`, its first run sent now.
fn start<U: Ui>(rt: &Runtime<U>, loops: &LoopHub, args: &str) -> Slash {
    let parsed = match parse(args) {
        Ok(parsed) => parsed,
        Err(Refused::NoPrompt) => {
            rt.hooks().error(LOOP_USAGE);
            return Slash::Done;
        }
        Err(Refused::OutOfRange(given)) => {
            rt.hooks().error(&format!(
                "{given} is no interval for a loop: from 1m to {}d. {LOOP_USAGE}",
                super::LOOP_LIFE_DAYS
            ));
            return Slash::Done;
        }
    };
    let cadence = parsed.every.map_or(Cadence::SelfPaced, Cadence::Every);
    let Ok((task, replaced)) = loops.start(&parsed.prompt, cadence) else {
        rt.hooks().error(&format!(
            "No room for another loop: {} run already. /loop stop <id> ends one.",
            super::MAX_LOOPS
        ));
        return Slash::Done;
    };
    if let Some(old) = replaced {
        rt.hooks().info(&format!(
            "Loop {} replaces self-paced loop {} (one runs at a time).",
            task.id, old.id
        ));
    }
    rt.hooks().info(&format!(
        "Loop {} started, {}: it runs now, ends after {} days, and /loop stop {} ends it sooner.",
        task.id,
        text::pace(&task),
        super::LOOP_LIFE_DAYS,
        task.id
    ));
    Slash::Send(text::first_run(&task))
}

/// Every loop, a line each.
pub(super) fn listed(loops: &LoopHub) -> String {
    let tasks = loops.list();
    if tasks.is_empty() {
        return "No loops in this conversation.".into();
    }
    let now = loops.now();
    let lines: Vec<String> = tasks
        .iter()
        .map(|t| {
            let next = match t.next {
                _ if t.dormant => text::DORMANT.into(),
                None => "waits for the model to schedule its next run".into(),
                Some(n) => format!("next run in {}", text::span(n.saturating_sub(now))),
            };
            let prompt: String = t.prompt.chars().take(60).collect();
            format!(
                "- {} ({}, run {}, {next}): {prompt}",
                t.id,
                text::pace(t),
                t.runs
            )
        })
        .collect();
    format!("Loops:\n{}", lines.join("\n"))
}
