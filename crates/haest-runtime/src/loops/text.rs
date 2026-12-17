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

/// How the loop runs, for a line: `every 5m`, `self-paced`.
pub(crate) fn pace(task: &LoopTask) -> String {
    match task.pace {
        Pace::Every(every) => format!("every {}", span(every)),
        Pace::SelfPaced => "self-paced".into(),
    }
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
    let life = if last {
        format!("its last run: the loop ended after {LOOP_LIFE_DAYS} days")
    } else {
        format!("ends in {}", span(task.expires.saturating_sub(now)))
    };
    let ask = match task.pace {
        Pace::SelfPaced if !last => NEXT_RUN.to_string(),
        Pace::SelfPaced => "The loop has ended: do not schedule another run.".to_string(),
        Pace::Every(_) => format!(
            "The loop runs again by itself; only the user can stop it (/loop stop {}).",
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
    let ask = match task.pace {
        Pace::SelfPaced => NEXT_RUN.to_string(),
        Pace::Every(every) => format!(
            "It runs again every {} for {LOOP_LIFE_DAYS} days; the user stops it with /loop stop {}.",
            span(every),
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
