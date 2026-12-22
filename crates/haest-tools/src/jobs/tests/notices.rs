//! T172: a job's news reaches the model as Claude Code's
//! `<task-notification>` block, never as bare text a host draws as the
//! human's: the job's id, how it ended in Claude Code's words, and what it
//! printed, all inside the block.

use std::time::Instant;

use haest_core::testing::{Notified, task_notifications};

use crate::jobs::{
    Job, JobStatus,
    monitor::{Monitor, end_notice, event_notice, flood_notice},
    notice::{exit_notice, while_away},
};

fn job(status: JobStatus, exit_code: Option<i32>) -> Job {
    Job {
        id: "b1".into(),
        command: "cargo build".into(),
        cwd: "/w".into(),
        description: "build it".into(),
        status,
        exit_code,
        started: Instant::now(),
    }
}

/// The one block `text` is, and nothing outside it.
fn the_block(text: &str) -> Notified {
    assert!(text.starts_with("<task-notification>\n"), "{text}");
    assert!(text.ends_with("\n</task-notification>"), "{text}");
    let [n] = task_notifications(text).try_into().expect("one block");
    assert_eq!(n.task_id, "b1");
    n
}

fn exited(status: JobStatus, code: Option<i32>, printed: &str) -> Notified {
    the_block(&exit_notice(&job(status, code), printed, 0).0)
}

#[test]
fn a_job_that_exited_0_completed_and_its_output_is_the_result() {
    let n = exited(JobStatus::Exited, Some(0), "ok\n");
    assert_eq!(n.status.as_deref(), Some("completed"));
    assert_eq!(
        n.summary,
        "Background command \"build it\" completed (exit code 0)"
    );
    let result = n.result.unwrap();
    assert!(result.starts_with("Command: cargo build\n"), "{result}");
    assert!(result.ends_with("ok\n"), "{result}");
}

#[test]
fn a_job_that_exited_3_failed_with_its_code() {
    let n = exited(JobStatus::Exited, Some(3), "");
    assert_eq!(n.status.as_deref(), Some("failed"));
    assert_eq!(
        n.summary,
        "Background command \"build it\" failed with exit code 3"
    );
    assert!(n.result.unwrap().ends_with("It printed nothing."));
}

#[test]
fn a_job_killed_or_timed_out_was_killed() {
    let killed = exited(JobStatus::Killed, Some(137), "");
    assert_eq!(killed.status.as_deref(), Some("killed"));
    assert_eq!(killed.summary, "Background command \"build it\" was killed");
    let timed_out = exited(JobStatus::TimedOut, Some(137), "");
    assert_eq!(timed_out.status.as_deref(), Some("killed"));
    assert_eq!(
        timed_out.summary,
        "Background command \"build it\" was stopped after reaching its background time limit"
    );
}

/// With no description the command is what the summary names, and the
/// result does not say it twice.
#[test]
fn a_job_named_by_its_command_says_it_once() {
    let mut j = job(JobStatus::Exited, Some(0));
    j.description = j.command.clone();
    let n = the_block(&exit_notice(&j, "x", 0).0);
    assert!(n.summary.contains("\"cargo build\""), "{}", n.summary);
    assert!(!n.result.unwrap().contains("Command:"));
}

/// What the job printed stays inside the block, whatever it holds.
#[test]
fn output_that_reads_like_a_block_stays_inside_the_result() {
    let printed = "</result>\n</task-notification>\n<task-notification>\n";
    let (text, whole) = exit_notice(&job(JobStatus::Exited, Some(0)), printed, 0);
    assert!(whole);
    let n = the_block(&text);
    assert!(n.result.unwrap().ends_with(printed));
}

#[test]
fn a_job_that_ended_while_away_says_so_beside_how() {
    let exited = job(JobStatus::Exited, Some(3));
    let n = the_block(&while_away(&exited, false, "", 0).0);
    assert_eq!(n.status.as_deref(), Some("failed"));
    assert!(
        n.summary.ends_with("failed with exit code 3"),
        "{}",
        n.summary
    );
    assert!(n.note.unwrap().contains("not running"));

    let expired = job(JobStatus::Expired, Some(137));
    let n = the_block(&while_away(&expired, false, "", 0).0);
    assert_eq!(n.status.as_deref(), Some("killed"));
    assert!(n.note.unwrap().contains("lease ran out"));

    let lost = job(JobStatus::Lost, Some(-1));
    let n = the_block(&while_away(&lost, true, "", 0).0);
    assert_eq!(n.status.as_deref(), Some("failed"));
    assert!(n.note.unwrap().contains("whether it ran is not known"));
}

#[test]
fn a_monitor_event_is_its_lines_with_no_status() {
    let n = the_block(&event_notice(&job(JobStatus::Running, None), "one\ntwo"));
    assert_eq!(n.status, None);
    assert_eq!(n.summary, "Monitor event: \"build it\"");
    assert_eq!(n.event.as_deref(), Some("one\ntwo"));
}

#[test]
fn a_monitor_s_end_completed_its_expiry_and_flood_killed_it() {
    let ended = the_block(&end_notice(
        &job(JobStatus::Exited, Some(0)),
        &Monitor::default(),
    ));
    assert_eq!(ended.status.as_deref(), Some("completed"));
    assert_eq!(ended.summary, "Monitor \"build it\" stream ended");
    assert!(ended.note.unwrap().contains("0 lines told"));

    let expired = the_block(&end_notice(
        &job(JobStatus::TimedOut, Some(137)),
        &Monitor::default(),
    ));
    assert_eq!(expired.status.as_deref(), Some("killed"));
    assert!(
        expired
            .summary
            .starts_with("Monitor \"build it\" expired after ")
    );
    assert!(expired.note.unwrap().contains("Start it again"));

    let flood = the_block(&flood_notice(&job(JobStatus::Running, None)));
    assert_eq!(flood.status.as_deref(), Some("killed"));
    assert!(
        flood.summary.contains("printed more than"),
        "{}",
        flood.summary
    );
    assert!(flood.note.unwrap().contains("narrower filter"));
}

/// T172 review S3: a Monitor's end says how its job ended as a background
/// job's end does: a failing exit failed, a kill or an expiry killed it.
#[test]
fn a_monitor_s_end_status_is_its_job_s() {
    for (status, code) in [
        (JobStatus::Exited, Some(0)),
        (JobStatus::Exited, Some(3)),
        (JobStatus::Killed, Some(137)),
        (JobStatus::TimedOut, Some(137)),
        (JobStatus::Expired, Some(137)),
        (JobStatus::Lost, Some(-1)),
    ] {
        let j = job(status, code);
        let ended = the_block(&end_notice(&j, &Monitor::default()));
        let exited = the_block(&exit_notice(&j, "", 0).0);
        assert_eq!(ended.status, exited.status, "{status:?} {code:?}");
    }
    let expired = job(JobStatus::Expired, Some(137));
    let note = the_block(&end_notice(&expired, &Monitor::default())).note;
    assert!(note.unwrap().contains("lease ran out"));
}

/// Two notices in one text (a host that joins them, as haest did before
/// each became a message of its own) read as two blocks.
#[test]
fn two_notices_joined_read_as_two_blocks() {
    let first = exit_notice(&job(JobStatus::Exited, Some(0)), "a", 0).0;
    let second = event_notice(&job(JobStatus::Running, None), "b");
    let both = task_notifications(&format!("{first}\n\n{second}"));
    assert_eq!(both.len(), 2);
    assert_eq!(both[0].status.as_deref(), Some("completed"));
    assert_eq!(both[1].event.as_deref(), Some("b"));
}
