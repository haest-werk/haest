//! What a loop tells the model and the human: a run's message, the
//! reminder at a self-paced loop's turn end, and how long a span is.

use super::{LOOP_LIFE_DAYS, LoopTask, Pace};

/// `90m` as a person reads it: `1h 30m`, `2d`, `45s`.
pub(crate) fn span(ms: u64) -> String {
    let s = ms.div_ceil(1000);
    let (d, h, m) = (s / 86_400, s % 86_400 / 3600, s % 3600 / 60);
    let parts: Vec<String> = [(d, "d"), (h, "h"), (m, "m")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, u)| format!("{n}{u}"))
        .collect();
    if parts.is_empty() {
        format!("{s}s")
    } else {
        parts.join(" ")
    }
}

/// How the loop runs, for a line: `every 5m`, `self-paced`, `cron 0 9 * * 1-5`,
/// `once at cron 30 14 28 2 *`.
pub(crate) fn pace(task: &LoopTask) -> String {
    match &task.pace {
        Pace::Every(every) => format!("every {}", span(*every)),
        Pace::SelfPaced => "self-paced".into(),
        Pace::Cron {
            cron,
            recurring: true,
        } => format!("cron {}", cron.text()),
        Pace::Cron { cron, .. } => format!("once at cron {}", cron.text()),
    }
}

/// A dormant loop's state in a listing, where a next run would be.
pub(crate) const DORMANT: &str = "dormant in this print-mode run (a resume without -p runs it)";

/// `at` (ms since the epoch) on the local wall clock, as a person reads
/// it: `Dec 17 10:35`.
pub(crate) fn local_time(at: u64) -> String {
    i64::try_from(at)
        .ok()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map_or_else(
            || format!("{at} ms"),
            |t| {
                t.with_timezone(&chrono::Local)
                    .format("%b %-d %H:%M")
                    .to_string()
            },
        )
}

/// The one-shot loops a resume found missed (their run came while haest was
/// not running), for the model: ended, and run only if the human says so.
/// Claude Code says the same of its missed one-shot tasks.
pub(super) fn missed(tasks: &[LoopTask]) -> String {
    let (these, them) = if tasks.len() == 1 {
        ("This one-shot loop was", "it has")
    } else {
        ("These one-shot loops were", "they have")
    };
    let listed: Vec<String> = tasks
        .iter()
        .map(|t| {
            let due = t
                .next
                .map_or_else(String::new, |n| format!(", due {}", local_time(n)));
            format!("{} ({}{due}):\n```\n{}\n```", t.id, pace(t), t.prompt)
        })
        .collect();
    format!(
        "[haest] {these} missed while haest was not running, and {them} ended. Do NOT run the prompt yet: ask the user whether to run it now, and run it only if they confirm.\n\n{}",
        listed.join("\n\n")
    )
}

/// What a self-paced run asks of the model before its turn ends.
const NEXT_RUN: &str = "Before you end this turn, call ScheduleWakeup to run the loop again, or ScheduleWakeup with stop: true once its goal is met or it cannot make progress (stopping is the loop's normal end).";

/// What a run of `task` sends the model, `last` when the loop's life is
/// over and this run is its final one. Its first line is what the human
/// sees as it arrives.
#[cfg_attr(
    not(any(feature = "session", test)),
    expect(dead_code, reason = "only a session's idle tick fires the loops")
)]
pub(super) fn run(task: &LoopTask, now: u64, last: bool) -> String {
    let once = task.pace.once();
    let life = if once {
        "its only run: the loop ends with it".to_string()
    } else if now >= task.expires {
        format!("its last run: the loop ended after {LOOP_LIFE_DAYS} days")
    } else if last {
        "its last run: its cron expression matches no time ahead".to_string()
    } else {
        format!("ends in {}", span(task.expires.saturating_sub(now)))
    };
    let ask = match task.pace {
        Pace::SelfPaced if !last => NEXT_RUN.to_string(),
        _ if last => "The loop has ended: do not schedule another run.".to_string(),
        Pace::Every(_) => format!(
            "The loop runs again by itself; the user ends it with /loop stop {0}, and CronDelete {0} ends it only when the user asks.",
            task.id
        ),
        Pace::Cron { .. } | Pace::SelfPaced => format!(
            "The loop runs again by itself at its next match; CronDelete {} ends it once its job is done or the user asks.",
            task.id
        ),
    };
    format!(
        "[Loop {} run {} ({}, {life}). This is the prompt the loop runs, not a new message from the user. Keep your reply to one line unless something changed or the loop's goal is met. {ask}]\n\n{}",
        task.id,
        task.runs,
        pace(task),
        task.prompt
    )
}

/// What `/loop` sends as its first run: the human started it just now.
pub(super) fn first_run(task: &LoopTask) -> String {
    let ask = match &task.pace {
        Pace::SelfPaced => NEXT_RUN.to_string(),
        Pace::Every(_) | Pace::Cron { .. } => format!(
            "It runs again {} for {LOOP_LIFE_DAYS} days; the user stops it with /loop stop {}.",
            pace(task),
            task.id
        ),
    };
    format!(
        "[The user started loop {} ({}) with /loop: run its prompt now. {ask}]\n\n{}",
        task.id,
        pace(task),
        task.prompt
    )
}

/// The one reminder at the end of a turn that left a self-paced loop
/// unscheduled.
pub(super) fn reminder(task: &LoopTask) -> String {
    format!(
        "[haest] Loop {} is self-paced, and nothing schedules its next run. Call ScheduleWakeup now to run it again, or ScheduleWakeup with stop: true if its goal is met or it cannot make progress; stopping is the loop's normal end. If this turn ends with neither, haest ends the loop.",
        task.id
    )
}
