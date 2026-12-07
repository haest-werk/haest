//! `wake_on_arrival` at the line prompt (`ui = line`, PLAN D93): what
//! arrives while the prompt waits for a line runs its turn with no key
//! pressed, and the line half typed is there again after it. The TUI's
//! pane does the same (`tui/wake.rs`).

mod support;

use std::time::Duration;

use support::{
    ControlDir, FakeModel, Home, Reply, bash,
    pty::{Pty, sized},
    reaped::Reaped,
    session::{Seat, on_terminal},
    wake::{Arrival, Front, since, wakes},
};

/// How long the prompt or a question may take to show.
const SHOWS: Duration = Duration::from_secs(30);

/// Waits until rustyline's prompt opens past byte `since`: it turns
/// bracketed paste on and starts drawing.
fn reads(pty: &Pty, at: usize) -> bool {
    pty.wait_for(SHOWS, |s| since(s, at).contains("\x1b[?2004h\x1b[?2026h"))
}

/// Waits until the approval asked past byte `at` is drawn and takes keys:
/// the terminal dropped what was typed ahead once more than `flushed`.
fn asked(pty: &Pty, at: usize, flushed: usize) -> bool {
    let shown = pty.wait_for(SHOWS, |s| {
        since(s, at).contains("[y]es / [a]lways / [N]o: ")
    });
    shown && pty.wait_for_flushes(SHOWS, flushed + 1)
}

/// The line prompt asks the terminal nothing as it starts.
fn start(_: &mut Pty) {}

/// The line prompt.
const LINE: Front = Front {
    flags: &["--ui", "line"],
    enter: "\n",
    start,
    reads,
    asked,
};

#[test]
fn a_background_jobs_end_wakes_the_line_prompt() {
    wakes(&LINE, Arrival::Job, "line-wake-job");
}

#[test]
fn a_background_subagents_answer_wakes_the_line_prompt() {
    wakes(&LINE, Arrival::Answered, "line-wake-answered");
}

#[test]
fn a_background_subagent_that_failed_wakes_the_line_prompt() {
    wakes(&LINE, Arrival::Failed, "line-wake-failed");
}

#[test]
fn a_background_subagent_stopped_by_its_cap_wakes_the_line_prompt() {
    wakes(&LINE, Arrival::Capped, "line-wake-capped");
}

#[test]
fn a_background_programs_end_wakes_the_line_prompt() {
    wakes(&LINE, Arrival::Program, "line-wake-program");
}

#[test]
fn a_peers_input_wakes_the_line_prompt() {
    wakes(&LINE, Arrival::Peer, "line-wake-peer");
}

#[test]
fn a_background_subagents_approval_is_asked_at_the_line_prompt_with_no_key() {
    wakes(&LINE, Arrival::Approval, "line-wake-approval");
}

/// A quit asked for (Ctrl+D, warned of an edit only in the sandbox) is
/// decided with nothing started by itself: a peer's input that comes
/// meanwhile waits for Enter, and the quits that follow (the second is
/// warned of it) run no turn.
#[test]
fn what_arrives_while_a_quit_is_decided_waits() {
    let home = Home::new("line-wake-quit");
    let control = ControlDir::new("line-wake-quit");
    let model = FakeModel::new([
        bash("echo sandboxed > new.txt"),
        Reply::Text("Started it.".into()),
        Reply::Text("ran a turn while quitting".into()),
    ]);
    home.serve(&model);
    let (mut pty, end) = sized(80, 24);
    let flag = control.flag();
    let socket = ["--control-socket", "command", flag.as_str()];
    let args = [
        "-m", "local:m", "--ui", "line", "--tools", "bash", "start it",
    ];
    let mut command = home.command(&[&socket[..], &args].concat());
    on_terminal(&mut command, &end, Seat::Detached);
    let mut child = Reaped(command.spawn().unwrap());
    assert!(
        pty.wait_for(SHOWS, |s| s.contains("Started it.")),
        "{}",
        pty.screen()
    );
    let at = pty.screen().find("Started it.").unwrap();
    assert!(reads(&pty, at), "{}", pty.screen());
    pty.type_keys("\x04");
    let warned = pty.wait_for(SHOWS, |s| s.contains("quit again to drop them"));
    assert!(warned, "no warning:\n{}", pty.screen());
    let at = pty.screen().find("quit again to drop them").unwrap();
    assert!(
        reads(&pty, at),
        "no prompt after the warning:\n{}",
        pty.screen()
    );
    let send = [
        "ctl",
        "send",
        &control.sid(),
        "a peer says hello",
        flag.as_str(),
    ];
    let _peer = Reaped(home.command(&send).spawn().unwrap());
    let waits = |s: &str| s.contains("Input from another program waits");
    let settled = pty.wait_for(SHOWS, |s| waits(s) || model.requests().len() > 2);
    assert!(settled && waits(&pty.screen()), "{}", pty.screen());
    // The prompt reads (the line went above it): Ctrl+D quits, or is warned
    // of the input that waits first, and the next one quits.
    pty.type_keys("\x04");
    let either = |s: &str| s.contains("have not run yet") || s.contains("Resume this conversation");
    assert!(
        pty.wait_for(SHOWS, either),
        "Ctrl+D did nothing:\n{}",
        pty.screen()
    );
    if let Some(at) = pty.screen().find("have not run yet") {
        assert!(reads(&pty, at), "no prompt after it:\n{}", pty.screen());
        pty.type_keys("\x04");
    }
    assert!(child.exits(Duration::from_secs(20)), "{}", pty.screen());
    assert_eq!(model.requests().len(), 2, "a turn ran:\n{}", pty.screen());
}
