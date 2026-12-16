//! What the model is told of a background job's end (T172): Claude Code's
//! `<task-notification>` block, in its words for a background command,
//! with the end of what the job printed. There is no read-back tool (T94
//! S5): the tail in the notice is how the model gets a job's output.

use haest_core::__private::{TaskNotification, TaskStatus};

use super::{Job, JobStatus};

/// How much of the output the model is shown of a job's end, at most
/// (bytes).
const TAIL: usize = 2_000;

/// The notice of `job`'s end, told as it ends (or told again after a stop
/// that came before the model took it in): how it ended, and the end of
/// `unread` (`missed` bytes before it the buffer could not hold). Also
/// whether the notice holds all of it.
pub(super) fn exit_notice(job: &Job, unread: &str, missed: usize) -> (String, bool) {
    told(ending(job, false), job, unread, missed)
}

/// The notice of `job`, which ended while no process held it: how
/// (`cut_off`: haest stopped while starting it, so whether it ran is not
/// known), and the end of `unread`, as [`exit_notice`].
pub(super) fn while_away(job: &Job, cut_off: bool, unread: &str, missed: usize) -> (String, bool) {
    let notice = if cut_off {
        TaskNotification::new(
            &job.id,
            format!("{} ended, and how is not known", named(job)),
        )
        .with_status(TaskStatus::Failed)
        .with_note("haest stopped while starting it, so whether it ran is not known.")
    } else {
        ending(job, true)
    };
    told(notice, job, unread, missed)
}

/// `Background command "X"`, X what `job` is for (its command when it was
/// given no description).
fn named(job: &Job) -> String {
    format!("Background command \"{}\"", job.description)
}

/// How `job` ended, as the block's `<status>`: a background job's and a
/// Monitor's alike.
pub(super) fn status_of(job: &Job) -> TaskStatus {
    match (job.status, job.exit_code) {
        (JobStatus::Exited, Some(0)) => TaskStatus::Completed,
        (JobStatus::TimedOut | JobStatus::Killed | JobStatus::Expired, _) => TaskStatus::Killed,
        // A failing exit, an exit whose code nobody saw, or Lost (a running
        // job is told no end).
        (JobStatus::Exited | JobStatus::Lost | JobStatus::Running, _) => TaskStatus::Failed,
    }
}

/// How `job` ended, in Claude Code's words; `away`: while this
/// conversation was not running.
fn ending(job: &Job, away: bool) -> TaskNotification {
    let it = named(job);
    let summary = match (job.status, job.exit_code) {
        (JobStatus::Exited, Some(0)) => format!("{it} completed (exit code 0)"),
        (JobStatus::Exited, Some(code)) => format!("{it} failed with exit code {code}"),
        (JobStatus::TimedOut, _) => {
            format!("{it} was stopped after reaching its background time limit")
        }
        (JobStatus::Killed | JobStatus::Expired, _) => format!("{it} was killed"),
        // Lost, or an exit whose code nobody saw.
        _ => format!("{it} ended, and how is not known"),
    };
    let notice = TaskNotification::new(&job.id, summary).with_status(status_of(job));
    match (job.status, away) {
        (JobStatus::Expired, _) => notice.with_note(
            "Its lease ran out: no process held it while this conversation was not running.",
        ),
        (_, true) => notice.with_note("It ended while this conversation was not running."),
        (_, false) => notice,
    }
}

/// `notice` with what `job` printed as its result: its command first when
/// the summary named it by its description, then the end of `unread`. Also
/// whether it holds all of it (`missed` bytes before it the buffer could
/// not hold).
fn told(notice: TaskNotification, job: &Job, unread: &str, missed: usize) -> (String, bool) {
    let tail = match unread.len() {
        0 => "It printed nothing.".to_string(),
        n if n <= TAIL => format!("What it printed:\n{unread}"),
        _ => {
            let mut from = unread.len() - TAIL;
            while !unread.is_char_boundary(from) {
                from += 1;
            }
            format!("The end of what it printed:\n{}", &unread[from..])
        }
    };
    let result = if job.description == job.command {
        tail
    } else {
        format!("Command: {}\n{tail}", job.command)
    };
    let notice = notice.with_result(result).render();
    (notice, missed == 0 && unread.len() <= TAIL)
}
