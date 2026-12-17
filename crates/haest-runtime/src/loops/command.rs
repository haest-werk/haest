//! `/loop`: start a loop, list them, stop them. A loop's first run is the
//! human's turn, sent now as Claude Code's `/loop` runs its prompt at once.

use super::{
    LoopHub, Pace,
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
        // `stop` and an id is the command; `/loop stop the server` is a prompt.
        (Some("stop"), Some(id), None) if is_id(id) => match loops.stop(id) {
            Some(task) => say(&format!("Stopped loop {}.", task.id)),
            None => rt
                .hooks()
                .error(&format!("No loop {id}. {}", listed(loops))),
        },
        _ => return start(rt, loops, args),
    }
    Slash::Done
}

/// Whether `word` has a loop id's shape, `loop-<n>`.
fn is_id(word: &str) -> bool {
    word.strip_prefix("loop-")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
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
                "{given} is no interval for a loop: from 1m to 7d. {LOOP_USAGE}"
            ));
            return Slash::Done;
        }
    };
    let pace = parsed.every.map_or(Pace::SelfPaced, Pace::Every);
    let Ok((task, replaced)) = loops.start(&parsed.prompt, pace) else {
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
fn listed(loops: &LoopHub) -> String {
    let tasks = loops.list();
    if tasks.is_empty() {
        return "No loops in this conversation.".into();
    }
    let now = loops.now();
    let lines: Vec<String> = tasks
        .iter()
        .map(|t| {
            let next = t.next.map_or_else(
                || "waits for the model to schedule its next run".into(),
                |n| format!("next run in {}", text::span(n.saturating_sub(now))),
            );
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
