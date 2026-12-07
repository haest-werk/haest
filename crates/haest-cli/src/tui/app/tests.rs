use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use haest::{
    LoopEvent, StopReason, Usage,
    wire::{Outbound, State},
};
use ratatui_core::{
    backend::{Backend, TestBackend},
    layout::Position,
};
use tokio::sync::mpsc;

use super::*;
use crate::{
    render::{
        Renderer,
        tests::{loop_frame, status_of, wire_frame},
    },
    tui::{PaneHandle, inline::tests::rows, keys::Act},
};

pub(in crate::tui) fn app(width: u16, height: u16) -> App<TestBackend> {
    let inline = Inline::new(TestBackend::new(width, height)).unwrap();
    let mut app = App::new(inline, Composer::new(None), false);
    app.draw(Instant::now()).unwrap();
    app
}

/// Everything above the pane, the scrollback first.
pub(in crate::tui) fn transcript(app: &App<TestBackend>) -> Vec<String> {
    let screen = app.inline.screen();
    let mut all = rows(screen.scrollback());
    let top = usize::from(app.inline.area().y);
    all.extend(rows(screen.buffer()).into_iter().take(top));
    all
}

/// The pane's rows.
pub(in crate::tui) fn pane(app: &App<TestBackend>) -> String {
    let area = app.inline.area();
    let screen = rows(app.inline.screen().buffer());
    screen[usize::from(area.y)..usize::from(area.bottom())].join("\n")
}

pub(in crate::tui) fn key(app: &mut App<TestBackend>, code: KeyCode, mods: KeyModifiers) -> Act {
    let act = app.key(KeyEvent::new(code, mods), Instant::now()).unwrap();
    app.draw(Instant::now()).unwrap();
    act
}

pub(in crate::tui) fn typed(app: &mut App<TestBackend>, text: &str) {
    for c in text.chars() {
        key(app, KeyCode::Char(c), KeyModifiers::NONE);
    }
}

/// A key read once the question drawn could be read: [`crate::ask::GRACE`]
/// after now, so after its first draw.
pub(in crate::tui) fn key_to_it(app: &mut App<TestBackend>, code: KeyCode, mods: KeyModifiers) {
    let at = Instant::now() + crate::ask::GRACE;
    app.key(KeyEvent::new(code, mods), at).unwrap();
    app.draw(Instant::now()).unwrap();
}

/// `text` typed to the question drawn, once it could be read ([`key_to_it`]).
pub(in crate::tui) fn typed_to_it(app: &mut App<TestBackend>, text: &str) {
    for c in text.chars() {
        key_to_it(app, KeyCode::Char(c), KeyModifiers::NONE);
    }
}

fn enter(app: &mut App<TestBackend>) {
    key(app, KeyCode::Enter, KeyModifiers::NONE);
}

/// The terminal asks `question` in the pane (`hidden`: an ANVIL `secret`).
fn ask(app: &mut App<TestBackend>, question: &str, hidden: bool) {
    let question = question.to_owned();
    let tone = Tone::Warning;
    app.receive(Handoff::Ask {
        question,
        hidden,
        tone,
    })
    .unwrap();
}

fn read(app: &mut App<TestBackend>) -> oneshot::Receiver<Typed> {
    let (tx, rx) = oneshot::channel();
    app.request(Request::Read(tx)).unwrap();
    app.draw(Instant::now()).unwrap();
    rx
}

/// The line the read waiting on `rx` was given, without when it was begun.
fn line_given(rx: &mut oneshot::Receiver<Typed>) -> String {
    match rx.try_recv().unwrap() {
        Typed::Line(given) => given.text,
        other => panic!("no line: {other:?}"),
    }
}

/// What the human writes shows in the pane as they edit it, several lines
/// too; Enter gives it to the prompt waiting, and leaves it in the
/// transcript as the line prompt does.
#[test]
fn the_composer_edits_in_the_pane_and_enter_gives_the_line_to_the_prompt() {
    let mut app = app(40, 10);
    typed(&mut app, "hello");
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    typed(&mut app, "X");
    key(&mut app, KeyCode::End, KeyModifiers::NONE);
    key(&mut app, KeyCode::Enter, KeyModifiers::SHIFT);
    typed(&mut app, "world");
    let shown = pane(&app);
    assert!(
        shown.contains("helXlo") && shown.contains("world"),
        "{shown}"
    );

    let mut line = read(&mut app);
    enter(&mut app);
    assert_eq!(line_given(&mut line), "helXlo\nworld");
    // The human's turn is the renderer's to draw, once the prompt has it.
    let said = transcript(&app).join("\n");
    assert!(!said.contains("helXlo"), "{said}");
    assert!(
        !pane(&app).contains("helXlo"),
        "the composer is empty again"
    );
}

/// A line typed while a turn runs waits, counted, and is the prompt's next
/// line, given when the prompt reads again after the turn.
#[test]
fn a_line_typed_while_a_turn_runs_waits_for_the_prompt() {
    let mut app = app(40, 10);
    typed(&mut app, "next");
    enter(&mut app);
    assert!(pane(&app).contains("1 waiting"), "counted:\n{}", pane(&app));
    app.receive(Handoff::Line(Tone::Dim, "the turn's last line".into()))
        .unwrap();
    let mut line = read(&mut app);
    assert_eq!(line_given(&mut line), "next");
    assert!(!pane(&app).contains("waiting"), "{}", pane(&app));
}

/// Ctrl+C at the prompt drops the line, as rustyline does; while a turn
/// runs it is the interrupt. Ctrl+D deletes, or on an empty line ends.
#[test]
fn ctrl_c_and_ctrl_d_mean_what_they_mean_at_the_line_prompt() {
    let mut app = app(40, 10);
    let mut line = read(&mut app);
    typed(&mut app, "half");
    let act = key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(act, Act::Nothing);
    assert_eq!(line.try_recv().unwrap(), Typed::Interrupted);
    assert!(!pane(&app).contains("half"));

    // No read waits: a turn runs.
    let act = key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(act, Act::Interrupt);

    typed(&mut app, "ab");
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    key(&mut app, KeyCode::Char('d'), KeyModifiers::CONTROL);
    let mut line = read(&mut app);
    enter(&mut app);
    assert_eq!(line_given(&mut line), "a");
    let mut line = read(&mut app);
    key(&mut app, KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert_eq!(line.try_recv().unwrap(), Typed::Eof);
}

/// A line is begun when the key or paste that took the composer from
/// empty to typed was read; emptied, it is begun again by the next one,
/// and a line dropped with Ctrl+C takes its start along (T47).
#[test]
fn a_line_is_begun_by_what_took_the_composer_from_empty() {
    let mut app = app(40, 10);
    let at = |s: u64| Instant::now() + std::time::Duration::from_secs(s);
    let press = |app: &mut App<TestBackend>, code: KeyCode, mods, when| {
        app.key(KeyEvent::new(code, mods), when).unwrap();
    };
    let none = KeyModifiers::NONE;
    let start = at(0);
    press(&mut app, KeyCode::Char('a'), none, start);
    press(&mut app, KeyCode::Char('b'), none, at(1));
    assert_eq!(app.begun, Some(start), "the first key begins it");
    press(&mut app, KeyCode::Backspace, none, at(2));
    press(&mut app, KeyCode::Backspace, none, at(3));
    assert_eq!(app.begun, None, "emptied, nothing is begun");

    let pasted = at(4);
    app.paste("yes", pasted);
    let mut line = read(&mut app);
    press(&mut app, KeyCode::Enter, none, at(5));
    let given = Given {
        text: "yes".into(),
        begun: Some(pasted),
    };
    assert_eq!(line.try_recv().unwrap(), Typed::Line(given));

    press(&mut app, KeyCode::Char('n'), none, at(6));
    let _line = read(&mut app);
    press(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL, at(7));
    assert_eq!(app.begun, None, "Ctrl+C drops the line and its start");
}

/// Ctrl+Z stops haest wherever the pane is (at the prompt, while an
/// approval waits) and types nothing; once haest goes on, the pane starts
/// again where the shell left the cursor, the composer as it was.
#[test]
fn ctrl_z_stops_haest_and_the_pane_starts_again_at_the_cursor() {
    let mut app = app(40, 14);
    typed(&mut app, "half");
    let act = key(&mut app, KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(act, Act::Stop);
    assert_eq!(app.composer.text(), "half");

    app.inline.leave().unwrap();
    let shell = Position::new(0, 6);
    let Ok(()) = app.inline.screen_mut().set_cursor_position(shell);
    app.inline.restart().unwrap();
    app.draw(Instant::now()).unwrap();
    assert_eq!(app.inline.area().y, 6);
    assert!(pane(&app).contains("half"), "{}", pane(&app));

    ask(&mut app, "Allow? [y]es / [N]o: ", false);
    app.draw(Instant::now()).unwrap();
    let act = key(&mut app, KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(act, Act::Stop);
}

/// The status row follows the stream's frames as the renderer sees them:
/// the tool that runs while it runs, the turn's tokens once it ends, the
/// model all along.
#[test]
fn the_status_row_follows_the_stream() {
    let mut app = app(80, 10);
    let (tx, mut handoffs) = mpsc::unbounded_channel();
    let mut renderer = Renderer::new(std::io::sink(), std::io::sink(), false, false);
    renderer.set_pane(Some(PaneHandle::new(tx)));
    let mut show = |app: &mut App<TestBackend>, frame| {
        renderer.frame(&frame, Instant::now());
        while let Ok(handoff) = handoffs.try_recv() {
            app.receive(handoff).unwrap();
        }
        app.draw(Instant::now()).unwrap();
    };
    let status = Outbound::Status(status_of(State::Running, "acme:model-7"));
    show(&mut app, wire_frame(1, status));
    let start = LoopEvent::ToolCallStart {
        id: "c1".into(),
        name: "Bash".into(),
    };
    show(&mut app, loop_frame(2, start));
    let running = pane(&app);
    assert!(
        running.contains("Bash") && running.contains("acme:model-7"),
        "{running}"
    );
    // A blank row between the transcript and what runs, as between blocks.
    let rows: Vec<&str> = running.lines().map(str::trim_end).collect();
    assert_eq!(rows[0], "", "{running}");
    assert!(rows[1].contains("Bash"), "{running}");
    assert!(rows[2].starts_with('─'), "{running}");

    let end = LoopEvent::turn_end(
        haest::TurnOutcome::new(StopReason::EndTurn),
        Usage::default().with_input(4321).with_output(98),
        1,
    );
    show(&mut app, loop_frame(3, end));
    let after = pane(&app);
    assert!(!after.contains("Bash"), "{after}");
    assert!(after.contains("4.3k in / 98 out"), "{after}");
    // Nothing runs: one blank row, never two.
    let rows: Vec<&str> = after.lines().map(str::trim_end).collect();
    assert_eq!(rows[0], "", "{after}");
    assert!(rows[1].starts_with('─'), "{after}");
}

/// haest exiting at once (the second Ctrl+C) asks the pane to leave: what
/// the renderer sent before (the answer's end) and what the pane held of
/// the answer go into the transcript before its rows are blanked, and the
/// exit is told it left.
#[test]
fn leaving_on_the_way_out_keeps_what_the_pane_held() {
    let inline = Inline::new(TestBackend::new(40, 10)).unwrap();
    let mut app = App::new(inline, Composer::new(None), true);
    app.receive(Handoff::Answer("Partway through a paragraph".into()))
        .unwrap();
    app.draw(Instant::now()).unwrap();
    let said = |app: &App<TestBackend>| transcript(app).join("\n");
    assert!(!said(&app).contains("Partway"), "{}", said(&app));

    let (left_tx, left) = std::sync::mpsc::sync_channel(1);
    app.receive(Handoff::Leave(left_tx)).unwrap();
    assert!(app.leaving());
    let (_tx, mut rest) = mpsc::unbounded_channel();
    let before = app.inline.area().y;
    let top = app.leave(&mut rest).unwrap();
    assert!(
        top > before,
        "the answer moved the pane down: {before} -> {top}"
    );
    // The restore blanks from there down (`restore::undo`); from where the
    // pane began before, it would blank the answer.
    app.inline.screen_mut().clear_from(top).unwrap();
    assert!(
        said(&app).contains("Partway through a paragraph"),
        "{}",
        said(&app)
    );
    assert!(left.try_recv().is_err(), "said before the terminal is back");
    app.left();
    assert!(left.try_recv().is_ok());
}

/// The answer goes into the transcript a whole line at a time; the line
/// still being written shows in the pane meanwhile.
#[test]
fn the_answer_streams_through_the_pane_into_the_transcript() {
    let mut app = app(40, 10);
    app.receive(Handoff::Answer("First line\nsecond ha".into()))
        .unwrap();
    app.draw(Instant::now()).unwrap();
    assert!(transcript(&app).iter().any(|l| l == "First line"));
    assert!(pane(&app).contains("second ha"));
    app.receive(Handoff::Answer("lf\n".into())).unwrap();
    app.draw(Instant::now()).unwrap();
    assert!(transcript(&app).iter().any(|l| l == "second half"));
    assert!(!pane(&app).contains("second"));
}

mod asking;
mod blocks;
mod compact;
mod resize;
mod stop;
mod wake;
