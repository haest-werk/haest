//! Lines typed while a turn runs: sent to the conversation at once (T68),
//! or kept for the prompt's next read.

use haest::{
    LoopEvent,
    wire::{Outbound, State},
};

use super::*;
use crate::render::tests::{loop_frame, status_of, wire_frame};

/// The pane's renderer saw a turn start and its tool call run.
fn running(app: &mut App<TestBackend>) {
    let (tx, mut handoffs) = mpsc::unbounded_channel();
    let mut renderer = Renderer::new(std::io::sink(), std::io::sink(), false, false);
    renderer.set_pane(Some(PaneHandle::new(tx)));
    let running = Outbound::Status(status_of(State::Running, "acme:model-7"));
    renderer.frame(&wire_frame(1, running), Instant::now());
    let start = LoopEvent::ToolCallStart {
        id: "c1".into(),
        name: "Bash".into(),
    };
    renderer.frame(&loop_frame(2, start), Instant::now());
    while let Ok(handoff) = handoffs.try_recv() {
        app.receive(handoff).unwrap();
    }
}

/// A line typed while a turn runs goes to the conversation at once (T68),
/// to join the turn at its next step: nothing waits in the pane, and the
/// prompt's next read never gets it. A slash command typed then is no
/// message for the model: it waits, counted, for the prompt's next read.
#[test]
fn a_line_typed_while_a_turn_runs_is_sent_at_once() {
    let mut app = app(40, 10);
    let (tx, mut sent) = mpsc::unbounded_channel();
    app.request(Request::SendAtOnce(tx)).unwrap();
    // No turn runs yet: a line waits for the prompt's read, as before.
    typed(&mut app, "early");
    enter(&mut app);
    assert!(sent.try_recv().is_err(), "nothing runs: not sent");
    let mut line = read(&mut app);
    assert_eq!(line.try_recv().unwrap(), Typed::Line("early".into()));
    // A turn runs (its tool call started): a line goes at once.
    running(&mut app);
    typed(&mut app, "next");
    enter(&mut app);
    assert!(matches!(sent.try_recv(), Ok(AtOnce::Line(l)) if l == "next"));
    assert!(!pane(&app).contains("waiting"), "{}", pane(&app));
    typed(&mut app, "/compact");
    enter(&mut app);
    assert!(sent.try_recv().is_err(), "a command is not sent");
    assert!(
        pane(&app).contains("queued  /compact"),
        "listed:\n{}",
        pane(&app)
    );
    let mut line = read(&mut app);
    assert_eq!(line.try_recv().unwrap(), Typed::Line("/compact".into()));
    // Up shows the line sent, as one the prompt read.
    let mut line = read(&mut app);
    key(&mut app, KeyCode::Up, KeyModifiers::NONE);
    key(&mut app, KeyCode::Up, KeyModifiers::NONE);
    enter(&mut app);
    assert_eq!(line.try_recv().unwrap(), Typed::Line("next".into()));
}

/// A blank line (spaces only) typed while a turn runs is nothing: never
/// kept, so no empty `queued` row shows and the next line still goes at
/// once (T96 review R1).
#[test]
fn a_blank_line_typed_while_a_turn_runs_is_dropped() {
    let mut app = app(40, 10);
    let (tx, mut sent) = mpsc::unbounded_channel();
    app.request(Request::SendAtOnce(tx)).unwrap();
    running(&mut app);
    typed(&mut app, "   ");
    enter(&mut app);
    assert!(app.typed.is_empty(), "kept: {:?}", app.typed);
    assert!(!pane(&app).contains("queued"), "{}", pane(&app));
    typed(&mut app, "next");
    enter(&mut app);
    assert!(matches!(sent.try_recv(), Ok(AtOnce::Line(l)) if l == "next"));
}

/// Ctrl+C, Esc or a hang-up after a line sent at once: the interrupt goes
/// the same way, behind the line, and the pane raises nothing ahead of it,
/// so the conversation holds the line when it stops the turn and gives it
/// back unread (T57). Raised by the pane, the interrupt could overtake the
/// line, which then ran as a turn of its own. Once nothing takes lines at
/// once, the interrupt is the pane's to raise.
#[test]
fn an_interrupt_after_a_line_sent_at_once_goes_behind_it() {
    type Interrupt = fn(&mut App<TestBackend>) -> Act;
    let interrupts: [(&str, Interrupt); 3] = [
        ("Ctrl+C", |app| {
            key(app, KeyCode::Char('c'), KeyModifiers::CONTROL)
        }),
        ("Esc", |app| key(app, KeyCode::Esc, KeyModifiers::NONE)),
        ("hang-up", |app| app.lost()),
    ];
    for (name, interrupt) in interrupts {
        let mut app = app(40, 10);
        let (tx, mut sent) = mpsc::unbounded_channel();
        app.request(Request::SendAtOnce(tx)).unwrap();
        running(&mut app);
        typed(&mut app, "typed ahead");
        enter(&mut app);
        assert_eq!(interrupt(&mut app), Act::Nothing, "{name}");
        let line = sent.try_recv();
        assert!(
            matches!(&line, Ok(AtOnce::Line(l)) if l == "typed ahead"),
            "{name}: {line:?}"
        );
        let next = sent.try_recv();
        assert!(matches!(next, Ok(AtOnce::Interrupt)), "{name}: {next:?}");
        drop(sent);
        assert_eq!(interrupt(&mut app), Act::Interrupt, "{name}");
    }
}

/// A line typed after a kept slash command waits behind it, never sent
/// ahead of it (T96 F11): `/clear` then `now do X` mid-turn run in that
/// order once the turn ends, so the model never reads X in the context
/// `/clear` is about to wipe.
#[test]
fn a_line_typed_after_a_kept_command_waits_behind_it() {
    let mut app = app(40, 10);
    let (tx, mut sent) = mpsc::unbounded_channel();
    app.request(Request::SendAtOnce(tx)).unwrap();
    running(&mut app);
    typed(&mut app, "/clear");
    enter(&mut app);
    typed(&mut app, "now do X");
    enter(&mut app);
    assert!(sent.try_recv().is_err(), "nothing sent past the command");
    let mut line = read(&mut app);
    assert_eq!(line.try_recv().unwrap(), Typed::Line("/clear".into()));
    let mut line = read(&mut app);
    assert_eq!(line.try_recv().unwrap(), Typed::Line("now do X".into()));
}
