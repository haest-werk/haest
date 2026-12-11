//! `wake_on_arrival` in the pane (PLAN D93): what arrives while the
//! composer is open starts its turn by itself, the composer keeping what
//! was typed, as at the line prompt (`wake.rs`); with `off` it waits for
//! Enter as it always did.

use serde_json::json;

use super::*;
use crate::support::{
    pty::SILENT_GRACE,
    wake::{Arrival, Front, wakes},
};

/// Waits until the pane has finished a frame past byte `since`.
fn reads(pty: &Pty, since: usize) -> bool {
    pty.drawn(since, Duration::from_secs(30), |_| true)
}

/// Waits until the pane has drawn the approval asked past byte `since`,
/// then until it takes keys ([`SILENT_GRACE`] on).
fn asked(pty: &Pty, since: usize, _flushed: usize) -> bool {
    let drawn = pty.drawn(since, Duration::from_secs(30), |s| {
        words(s).contains(&"[N]o:")
    });
    std::thread::sleep(SILENT_GRACE);
    drawn
}

/// The terminal was told a turn runs (the composer stays open): the
/// working state (OSC 7501), sent at each of the turn's events. The status
/// row's "Ctrl+C to stop" proves it as well, but a woken turn that runs and
/// ends between two of the pane's frames never draws it (review N1).
fn gave_way(shown: &str) -> bool {
    shown.contains("\x1b]7501;state=working")
}

/// The pane.
const PANE_FRONT: Front = Front {
    flags: &["--ui", "tui"],
    enter: "\r",
    start: answer_the_panes_questions,
    reads,
    asked,
    gave_way,
    vars: &[],
};

#[test]
fn a_background_jobs_end_wakes_the_pane() {
    wakes(&PANE_FRONT, Arrival::Job, "tui-wake-job");
}

#[test]
fn a_background_subagents_answer_wakes_the_pane() {
    wakes(&PANE_FRONT, Arrival::Answered, "tui-wake-answered");
}

#[test]
fn a_background_subagent_that_failed_wakes_the_pane() {
    wakes(&PANE_FRONT, Arrival::Failed, "tui-wake-failed");
}

#[test]
fn a_background_subagent_stopped_by_its_cap_wakes_the_pane() {
    wakes(&PANE_FRONT, Arrival::Capped, "tui-wake-capped");
}

#[test]
fn a_background_programs_end_wakes_the_pane() {
    wakes(&PANE_FRONT, Arrival::Program, "tui-wake-program");
}

#[test]
fn a_peers_input_wakes_the_pane() {
    wakes(&PANE_FRONT, Arrival::Peer, "tui-wake-peer");
}

#[test]
fn a_background_subagents_approval_is_asked_in_the_pane_with_no_key() {
    wakes(&PANE_FRONT, Arrival::Approval, "tui-wake-approval");
}

/// `wake_on_arrival = off`: a background job's end waits for Enter in the
/// pane, as it always did. One Ctrl+D then warns of the turn that has not
/// run.
#[test]
fn with_wake_on_arrival_off_an_arrival_waits_for_enter() {
    let home = Home::new("tui-wake-off");
    let job = json!({"command": "sleep 1", "description": "wait", "run_in_background": true});
    let model = FakeModel::new([
        Reply::Tool("Bash".into(), job),
        Reply::Text("Started a job.".into()),
        Reply::Text("ran a turn nobody pressed Enter for".into()),
    ]);
    home.serve(&model);
    let (mut pty, end) = sized(80, 24);
    let mut command = pane_command(&home, &["--tools", "bash", "start a job"], &end);
    command.env("HAEST_WAKE_ON_ARRIVAL", "off");
    let mut child = Reaped(command.spawn().unwrap());
    answer_the_panes_questions(&mut pty);
    let waits = |s: &str| s.contains("press Enter");
    let arrived = pty.wait_for(Duration::from_secs(30), waits);
    assert!(arrived, "the job's end never waited:\n{:?}", pty.screen());
    pty.type_keys("\x04");
    let warned = pty.wait_for(Duration::from_secs(10), |s| s.contains("have not run yet"));
    assert!(warned, "no warning:\n{:?}", pty.screen());
    assert_eq!(model.requests().len(), 2, "{:?}", pty.screen());
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    assert_eq!(model.requests().len(), 2, "quitting ran the turn");
}
