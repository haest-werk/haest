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
    assert_eq!(
        line.try_recv().unwrap(),
        Typed::Line("helXlo\nworld".into())
    );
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
    assert_eq!(line.try_recv().unwrap(), Typed::Line("next".into()));
    assert!(!pane(&app).contains("waiting"), "{}", pane(&app));
}

/// Lines typed while a turn runs, then Ctrl+C: the stop, and the lines go
/// back into the composer in the order typed, in front of what is being
/// written, the caret where the human was typing; none reaches the prompt.
/// Without the stop they are the prompt's next lines.
#[test]
fn lines_typed_while_a_turn_runs_go_back_into_the_composer_at_the_stop() {
    for stop in [true, false] {
        let mut app = app(40, 12);
        for line in ["first", "second"] {
            typed(&mut app, line);
            enter(&mut app);
        }
        typed(&mut app, "now");
        key(&mut app, KeyCode::Left, KeyModifiers::NONE);
        let mut line = if stop {
            let act = key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
            assert_eq!(act, Act::Interrupt);
            assert!(!pane(&app).contains("waiting"), "{}", pane(&app));
            typed(&mut app, "X");
            read(&mut app)
        } else {
            read(&mut app)
        };
        if stop {
            assert!(line.try_recv().is_err(), "nothing reached the prompt");
            enter(&mut app);
            let back = Typed::Line("first\n\nsecond\n\nnoXw".into());
            assert_eq!(line.try_recv().unwrap(), back);
        } else {
            assert_eq!(line.try_recv().unwrap(), Typed::Line("first".into()));
        }
    }
}

/// Text the conversation gave back unread goes into the composer in front
/// of what is written, the caret where it was; it is not sent.
#[test]
fn text_given_back_goes_into_the_composer_unsent() {
    let mut app = app(40, 10);
    typed(&mut app, "later");
    let text = "typed before".to_owned();
    app.request(Request::GiveBack { sent: 1, text }).unwrap();
    typed(&mut app, "!");
    let mut line = read(&mut app);
    assert!(line.try_recv().is_err(), "nothing was sent");
    enter(&mut app);
    let back = Typed::Line("typed before\n\nlater!".into());
    assert_eq!(line.try_recv().unwrap(), back);
}

/// T57 B8: texts given back by replies of their own go into the composer in
/// the order they were sent, whichever came first, in front of a draft in
/// more than one byte a character, the caret where the human was in it;
/// nothing is sent.
#[test]
fn texts_given_back_one_by_one_keep_the_order_sent() {
    for back in [[(1, "ett"), (2, "två")], [(2, "två"), (1, "ett")]] {
        let mut app = app(40, 10);
        typed(&mut app, "héj");
        key(&mut app, KeyCode::Left, KeyModifiers::NONE);
        for (sent, text) in back {
            let text = text.to_owned();
            app.request(Request::GiveBack { sent, text }).unwrap();
        }
        typed(&mut app, "!");
        let mut line = read(&mut app);
        assert!(line.try_recv().is_err(), "nothing was sent");
        enter(&mut app);
        let given = Typed::Line("ett\n\ntvå\n\nhé!j".into());
        assert_eq!(line.try_recv().unwrap(), given, "{back:?}");
    }
}

/// T57 B6: Esc while a turn runs stops it as Ctrl+C does: the lines typed
/// meanwhile go back into the composer, unrun. At the prompt Esc does
/// nothing.
#[test]
fn esc_while_a_turn_runs_stops_it_and_gives_the_lines_back() {
    let mut app = app(40, 10);
    typed(&mut app, "ahead");
    enter(&mut app);
    typed(&mut app, "half");
    assert_eq!(
        key(&mut app, KeyCode::Esc, KeyModifiers::NONE),
        Act::Interrupt
    );
    let mut line = read(&mut app);
    assert!(line.try_recv().is_err(), "nothing runs");
    assert_eq!(
        key(&mut app, KeyCode::Esc, KeyModifiers::NONE),
        Act::Nothing
    );
    enter(&mut app);
    let back = Typed::Line("ahead\n\nhalf".into());
    assert_eq!(line.try_recv().unwrap(), back);
}

/// Round 2 U-B2: the human typed a draft and went Up to an older line when
/// text comes back into the composer (the lines typed while a turn ran, at
/// the stop; a text the conversation gave back): it goes in front of the
/// draft, not of the older line, and the draft is kept. Without Up the same.
#[test]
fn text_coming_back_while_up_shows_an_older_line_keeps_the_draft() {
    for up in [true, false] {
        for stop in [true, false] {
            let mut app = app(40, 12);
            app.request(Request::Remember("older".into())).unwrap();
            if stop {
                typed(&mut app, "ahead");
                enter(&mut app);
            }
            typed(&mut app, "draft");
            if up {
                key(&mut app, KeyCode::Up, KeyModifiers::NONE);
                assert!(pane(&app).contains("older"), "{}", pane(&app));
            }
            let front = if stop {
                let esc = key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
                assert_eq!(esc, Act::Interrupt);
                "ahead"
            } else {
                let text = "sent".to_owned();
                app.request(Request::GiveBack { sent: 1, text }).unwrap();
                "sent"
            };
            let mut line = read(&mut app);
            assert!(line.try_recv().is_err(), "nothing runs");
            enter(&mut app);
            let back = Typed::Line(format!("{front}\n\ndraft"));
            assert_eq!(line.try_recv().unwrap(), back, "up {up}, stop {stop}");
        }
    }
}

/// Round 3 U2: the human went Up to an older line and edited it when text
/// comes back: the edit is what they are writing now, so it stays, the
/// draft from before Up after it, and what came back goes in front.
#[test]
fn text_coming_back_after_an_older_line_was_edited_keeps_the_edit_and_the_draft() {
    for stop in [true, false] {
        let mut app = app(60, 12);
        app.request(Request::Remember("fix tests".into())).unwrap();
        if stop {
            typed(&mut app, "ahead");
            enter(&mut app);
        }
        typed(&mut app, "draft");
        key(&mut app, KeyCode::Up, KeyModifiers::NONE);
        typed(&mut app, " in core");
        let front = if stop {
            let esc = key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
            assert_eq!(esc, Act::Interrupt);
            "ahead"
        } else {
            let text = "sent".to_owned();
            app.request(Request::GiveBack { sent: 1, text }).unwrap();
            "sent"
        };
        let mut line = read(&mut app);
        enter(&mut app);
        let back = Typed::Line(format!("{front}\n\nfix tests in core\n\ndraft"));
        assert_eq!(line.try_recv().unwrap(), back, "stop {stop}");
    }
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
    assert_eq!(line.try_recv().unwrap(), Typed::Line("a".into()));
    let mut line = read(&mut app);
    key(&mut app, KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert_eq!(line.try_recv().unwrap(), Typed::Eof);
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
