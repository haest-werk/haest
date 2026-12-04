use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use haest::{
    LoopEvent, StopReason, Usage,
    wire::{Outbound, Snapshot, State},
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
        tests::{loop_frame, wire_frame},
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

fn enter(app: &mut App<TestBackend>) {
    key(app, KeyCode::Enter, KeyModifiers::NONE);
}

/// The terminal asks `question` in the pane (`hidden`: an ANVIL `secret`).
fn ask(app: &mut App<TestBackend>, question: &str, hidden: bool) {
    let question = question.to_owned();
    app.receive(Handoff::Ask { question, hidden }).unwrap();
}

/// Its prompter waits for the answer: what it gets.
fn reply(app: &mut App<TestBackend>) -> oneshot::Receiver<Option<String>> {
    let (to, given) = oneshot::channel();
    app.receive(Handoff::Reply(to)).unwrap();
    given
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
    let status = Outbound::Status(Snapshot {
        state: State::Running,
        session: "s".into(),
        model_spec: "acme:model-7".into(),
        ..Snapshot::default()
    });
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

    let end = LoopEvent::TurnEnd {
        stop_reason: StopReason::EndTurn,
        usage: Usage {
            input: 4321,
            output: 98,
            ..Usage::default()
        },
        duration_ms: 1,
        error: None,
        limit: None,
    };
    show(&mut app, loop_frame(3, end));
    let after = pane(&app);
    assert!(!after.contains("Bash"), "{after}");
    assert!(after.contains("4.3k in / 98 out"), "{after}");
    // Nothing runs: one blank row, never two.
    let rows: Vec<&str> = after.lines().map(str::trim_end).collect();
    assert_eq!(rows[0], "", "{after}");
    assert!(rows[1].starts_with('─'), "{after}");
}

/// Keys typed before an approval's question showed (typed ahead while the
/// turn ran) answer nothing; keys typed once it shows do. A paste too.
#[test]
fn keys_typed_before_an_approval_showed_do_not_answer_it() {
    let mut app = app(60, 12);
    let before = Instant::now();
    ask(&mut app, "Bash: rm -rf build\nAllow? [y]es / [n]o: ", false);
    let press = |app: &mut App<TestBackend>, code, at| {
        app.key(KeyEvent::new(code, KeyModifiers::NONE), at)
            .unwrap();
    };
    app.paste("yes", before);
    press(&mut app, KeyCode::Char('y'), before);
    press(&mut app, KeyCode::Enter, before);
    assert!(!app.replied(), "typed ahead, it answered:\n{}", pane(&app));

    app.draw(Instant::now()).unwrap();
    let after = Instant::now();
    press(&mut app, KeyCode::Char('n'), after);
    press(&mut app, KeyCode::Enter, after);
    let mut given = reply(&mut app);
    assert_eq!(given.try_recv().unwrap(), Some("n\n".to_owned()));
}

/// y then Ctrl+D at an approval in the pane answers nothing, as at the line
/// prompt (RS-INT-11, fail closed): Ctrl+D means leave, and only Enter ends
/// an answer.
#[test]
fn a_key_then_ctrl_d_at_an_approval_is_no_answer() {
    let mut app = app(60, 12);
    ask(&mut app, "Bash: rm -rf build\nAllow? [y]es / [N]o: ", false);
    app.draw(Instant::now()).unwrap();
    let mut given = reply(&mut app);
    typed(&mut app, "y");
    key(&mut app, KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert_eq!(given.try_recv().unwrap(), None);
}

/// Esc at a question in the pane gives no answer, as Ctrl+D: an empty line
/// would answer an ANVIL question with its defaults, a choice the human
/// never made. An approval given none is denied, as ever.
#[test]
fn esc_at_a_question_is_no_answer() {
    let mut app = app(60, 12);
    ask(&mut app, "deploy: where to?\nType 1 to 2: ", false);
    app.draw(Instant::now()).unwrap();
    let mut given = reply(&mut app);
    typed(&mut app, "2");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(given.try_recv().unwrap(), None);
}

/// The terminal hangs up while an approval waits, a y typed to it: the
/// approval gets no answer (refused, as at a line prompt whose terminal
/// closed, RS-INT-11), and the turn waiting on it is interrupted.
#[test]
fn a_hang_up_at_an_approval_is_no_answer() {
    let mut app = app(60, 12);
    ask(&mut app, "Bash: rm -rf build\nAllow? [y]es / [N]o: ", false);
    app.draw(Instant::now()).unwrap();
    let mut given = reply(&mut app);
    typed(&mut app, "y");
    assert_eq!(app.lost(), Act::Interrupt);
    assert_eq!(given.try_recv().unwrap(), None);
}

/// A hidden answer (an ANVIL `secret`) typed in the pane never shows, there
/// or in the transcript once answered, and reaches the question whole.
#[test]
fn a_hidden_answer_never_shows_in_the_pane() {
    let mut app = app(60, 12);
    ask(&mut app, "token: field 1 of 1\nToken: ", true);
    app.draw(Instant::now()).unwrap();
    let mut given = reply(&mut app);
    typed(&mut app, "s3cr3t");
    let shown = pane(&app);
    assert!(shown.contains("Token:"), "{shown}");
    assert!(!shown.contains("s3cr3t"), "{shown}");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(given.try_recv().unwrap(), Some("s3cr3t\n".to_owned()));
    app.receive(Handoff::AskOver).unwrap();
    app.draw(Instant::now()).unwrap();
    let said = transcript(&app).join("\n");
    assert!(said.contains("Token:"), "{said}");
    assert!(!said.contains("s3cr3t"), "{said}");
}

/// A secret typed, and Enter pressed, before its prompter waits for the
/// answer never shows either: the pane knows it is hidden from the
/// question's first draw, not from the wait one task later.
#[test]
fn a_secret_answered_before_its_prompter_waits_never_shows() {
    let mut app = app(60, 12);
    ask(&mut app, "token: field 1 of 1\nToken: ", true);
    app.draw(Instant::now()).unwrap();
    typed(&mut app, "s3cr3t");
    app.draw(Instant::now()).unwrap();
    let shown = pane(&app);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let mut given = reply(&mut app);
    app.receive(Handoff::AskOver).unwrap();
    app.draw(Instant::now()).unwrap();
    let said = transcript(&app).join("\n");
    assert!(!shown.contains("s3cr3t"), "shown as typed:\n{shown}");
    assert!(!said.contains("s3cr3t"), "in the transcript:\n{said}");
    assert_eq!(given.try_recv().unwrap(), Some("s3cr3t\n".to_owned()));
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

/// The first draw after the screen narrowed measures the pane at the new
/// width: a composer line that now takes two rows gets both.
#[test]
fn the_first_draw_after_a_resize_measures_the_pane_at_the_new_width() {
    let mut app = app(40, 10);
    typed(&mut app, &"a".repeat(30));
    app.inline.screen_mut().resize(20, 10);
    app.draw(Instant::now()).unwrap();
    let shown = pane(&app);
    assert_eq!(shown.matches('a').count(), 30, "{shown}");
}

/// An answer that comes right after the screen narrowed (a list item whole
/// in its first piece) is drawn at the new width: the item's rows under
/// its first are indented under its text, not cut from a wider row.
#[test]
fn an_answer_right_after_a_resize_is_drawn_at_the_new_width() {
    let inline = Inline::new(TestBackend::new(40, 10)).unwrap();
    let mut app = App::new(inline, Composer::new(None), true);
    app.draw(Instant::now()).unwrap();
    app.inline.screen_mut().resize(20, 10);
    let text = "- one two three four five six seven eight nine\n- next\n";
    app.receive(Handoff::Answer(text.into())).unwrap();
    app.draw(Instant::now()).unwrap();
    let said = transcript(&app);
    let five = said.iter().find(|row| row.contains("five"));
    assert!(five.is_some_and(|row| row.starts_with("  ")), "{said:?}");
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

mod blocks;
