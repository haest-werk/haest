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
    wake::{Arrival, Front, since, wakes, wakes_once_a_search_ends},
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

/// rustyline's read ended: it turned bracketed paste off.
fn gave_way(shown: &str) -> bool {
    shown.contains("\x1b[?2004l")
}

/// The line prompt.
const LINE: Front = Front {
    flags: &["--ui", "line"],
    enter: "\n",
    start,
    reads,
    asked,
    gave_way,
    vars: &[],
};

/// The line prompt with `NO_COLOR`: rustyline draws no color then.
const LINE_NO_COLOR: Front = Front {
    vars: &[("NO_COLOR", "1")],
    ..LINE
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

#[test]
fn with_no_color_a_background_jobs_end_still_wakes_the_line_prompt() {
    wakes(&LINE_NO_COLOR, Arrival::Job, "line-wake-no-color-job");
}

#[test]
fn with_no_color_an_approval_is_still_asked_at_the_line_prompt_with_no_key() {
    wakes(&LINE_NO_COLOR, Arrival::Approval, "line-wake-no-color");
}

#[test]
fn a_turn_that_wakes_during_a_history_search_shows_where_the_prompt_was() {
    wakes_once_a_search_ends(&LINE, Arrival::Job, "line-wake-search");
}

#[test]
fn an_approval_during_a_history_search_says_it_waits_for_enter() {
    wakes_once_a_search_ends(&LINE, Arrival::Approval, "line-wake-search-ask");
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
    // The prompt reads (the line went above it): Ctrl+D is warned of the
    // input that waits too (T44), and the next one quits.
    pty.type_keys("\x04");
    let warned = pty.wait_for(SHOWS, |s| s.contains("have not run yet"));
    assert!(warned, "not warned of the input:\n{}", pty.screen());
    let at = pty.screen().find("have not run yet").unwrap();
    assert!(reads(&pty, at), "no prompt after it:\n{}", pty.screen());
    pty.type_keys("\x04");
    assert!(child.exits(Duration::from_secs(20)), "{}", pty.screen());
    assert_eq!(model.requests().len(), 2, "a turn ran:\n{}", pty.screen());
}

/// With `max_agent_turns = 1`, a peer's input runs as a turn by itself and
/// the next one is held for the human's next message: one Ctrl+D is warned
/// of it, as of anything that waits, in words that offer no Enter for it,
/// and the next quits with no turn run for it (review B1: the held input
/// was not counted, so one Ctrl+D quit and dropped it unwarned).
#[test]
fn what_the_gate_holds_is_warned_of_at_a_quit() {
    let home = Home::new("line-wake-held");
    let control = ControlDir::new("line-wake-held");
    let model = FakeModel::new([
        Reply::Text("Started it.".into()),
        Reply::Text("Took the first.".into()),
        Reply::Text("ran the held input".into()),
    ]);
    home.serve(&model);
    let (mut pty, end) = sized(80, 24);
    let flag = control.flag();
    let socket = ["--control-socket", "command", flag.as_str()];
    let args = ["-m", "local:m", "--ui", "line", "start it"];
    let mut command = home.command(&[&socket[..], &args].concat());
    command.env("HAEST_MAX_AGENT_TURNS", "1");
    on_terminal(&mut command, &end, Seat::Detached);
    let mut child = Reaped(command.spawn().unwrap());
    let sid = control.sid();
    let send = |text: &str| {
        let send = ["ctl", "send", &sid, text, flag.as_str()];
        Reaped(home.command(&send).spawn().unwrap())
    };
    let shown = |pty: &Pty, what: &str| {
        let came = pty.wait_for(SHOWS, |s| s.contains(what));
        assert!(came, "no {what:?}:\n{}", pty.screen());
        let at = pty.screen().find(what).unwrap();
        assert!(
            reads(pty, at),
            "no prompt after {what:?}:\n{}",
            pty.screen()
        );
    };
    shown(&pty, "Started it.");
    let _first = send("a peer says one");
    shown(&pty, "Took the first.");
    let _second = send("a peer says two");
    let held = pty.wait_for(SHOWS, |s| s.contains("haest is holding messages"));
    assert!(held, "the second was not held:\n{}", pty.screen());
    pty.type_keys("\x04");
    shown(
        &pty,
        "Messages haest holds for your next message have not run yet",
    );
    pty.type_keys("\x04");
    assert!(child.exits(Duration::from_secs(20)), "{}", pty.screen());
    assert_eq!(model.requests().len(), 2, "a turn ran:\n{}", pty.screen());
}
