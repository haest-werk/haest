//! The human's turn on the screen.

use std::{sync::mpsc, time::Instant};

use haest::{
    LoopEvent, StopReason,
    session::Frame,
    wire::{Outbound, State},
};

use super::*;
use crate::render::{
    screen::{Pipe, Tty},
    tests::{answer, loop_frame, read_result, status_of, turn_end, wire_frame},
};

fn texts(rows: &[Line]) -> Vec<String> {
    rows.iter().map(Line::text).collect()
}

/// A turn is a bar the block's width: the accent's `❯` first, every span
/// on the bar's tint.
#[test]
fn the_humans_turn_is_a_bar_led_by_the_accents_prompt() {
    let dark = palette::dark();
    let rows = echo_rows("hello", 20, &dark);
    assert_eq!(texts(&rows), [format!("❯ hello{:13}", "")]);
    let lead = &rows[0].spans[0];
    assert_eq!(lead.style.fg, Some(dark.accent));
    let all = rows.iter().flat_map(|r| &r.spans);
    assert!(all.clone().all(|s| s.style.bg == Some(dark.bar.on)));
}

/// A long turn, and one of several lines, goes on under its first row's
/// text, every row as wide as the bar.
#[test]
fn a_long_turn_goes_on_under_its_first_rows_text() {
    let rows = echo_rows("one two three four\nfive", 12, &palette::dark());
    let texts = texts(&rows);
    assert!(texts.len() >= 3, "{texts:?}");
    assert!(texts[0].starts_with("❯ one"), "{texts:?}");
    assert!(texts[1..].iter().all(|t| t.starts_with("  ")), "{texts:?}");
    assert!(rows.iter().all(|r| r.width() == 12), "{texts:?}");
    assert_eq!(texts.last().unwrap().trim(), "five");
}

/// The rows rustyline's prompt took, as it lays them out: a row filled to
/// the last column pushes the caret onto the next; a character too wide
/// for what is left of a row starts the next.
#[test]
fn the_prompts_rows_are_rustylines() {
    assert_eq!(prompt_rows("", 80), 1);
    assert_eq!(prompt_rows("hi", 80), 1);
    assert_eq!(prompt_rows(&"x".repeat(77), 80), 1);
    assert_eq!(prompt_rows(&"x".repeat(78), 80), 2);
    assert_eq!(prompt_rows(&"x".repeat(79), 80), 2);
    assert_eq!(prompt_rows("a\nb", 80), 2);
    assert_eq!(prompt_rows("あ", 4), 2);
    assert_eq!(prompt_rows("aあ", 4), 2);
    assert_eq!(prompt_rows(&"x".repeat(200), 80), 3);
}

/// A renderer at a terminal, its turn echoed, as `Renderer::terminal` sets
/// one up there; `no_color` as `NO_COLOR` says.
fn at_a_terminal(
    tty: &Tty,
    no_color: bool,
) -> Renderer<super::super::screen::Pipe, super::super::screen::Pipe> {
    let (out, err) = tty.pipes();
    Renderer::new(out, err, false, true)
        .with_no_color(no_color)
        .with_echo(true)
}

/// In the line mode the turn takes the place of the rows the prompt left,
/// a block like any other: a blank row before it, and before the next
/// prompt.
#[test]
fn the_line_prompts_rows_are_drawn_again_as_the_turn() {
    let tty = Tty::default();
    let mut r = at_a_terminal(&tty, false);
    let (mut rustyline, _) = tty.pipes();
    r.note(super::super::Tone::Dim, "before");
    r.prompt_opens(None);
    rustyline.write_all(b"\xe2\x9d\xaf first\n").unwrap();
    r.prompt_closes(Some("first"));
    r.prompt_opens(None);
    rustyline.write_all(b"\xe2\x9d\xaf second\n").unwrap();
    r.prompt_closes(Some("second"));
    let rows: Vec<String> = tty.rows().iter().map(|r| r.trim_end().to_owned()).collect();
    assert_eq!(rows, ["before", "", "❯ first", "", "❯ second"]);
    assert!(
        tty.err().contains("\x1b[48;"),
        "on the bar: {:?}",
        tty.err()
    );
}

/// An empty line leaves nothing of the prompt's row.
#[test]
fn an_empty_line_leaves_nothing() {
    let tty = Tty::default();
    let mut r = at_a_terminal(&tty, false);
    let (mut rustyline, _) = tty.pipes();
    r.note(super::super::Tone::Dim, "before");
    r.prompt_opens(None);
    rustyline.write_all("❯ \n".as_bytes()).unwrap();
    r.prompt_closes(Some("  "));
    assert_eq!(tty.rows(), ["before"]);
}

/// With `NO_COLOR` the turn is `❯ text`: no color, no bar's padding.
#[test]
fn with_no_color_the_turn_is_plain() {
    let tty = Tty::default();
    let mut r = at_a_terminal(&tty, true);
    r.echo("hi there");
    assert_eq!(tty.err(), "\n❯ hi there\n");
}

/// The line prompt as rustyline draws it on a [`Tty`]'s stderr: its `❯ `
/// once it opens, then each line handed to its printer written over it,
/// the prompt drawn again below.
struct LinePrompt {
    screen: Pipe,
    printed: mpsc::Receiver<String>,
}

impl LinePrompt {
    fn opens(&mut self) {
        self.screen.write_all("❯ ".as_bytes()).unwrap();
    }

    fn prints(&mut self) {
        for line in self.printed.try_iter() {
            write!(self.screen, "\r\x1b[J{line}\n❯ ").unwrap();
        }
    }
}

/// A turn's frames: `events` of the conversation's own turn, then the
/// session's idle status, which brings the line that ends the turn.
fn turn(events: Vec<LoopEvent>) -> Vec<Frame> {
    let mut frames: Vec<Frame> = (1..).zip(events).map(|(n, e)| loop_frame(n, e)).collect();
    let idle = Outbound::Status(status_of(State::Idle, "m"));
    let seq = frames.last().map_or(0, |f| f.seq) + 1;
    frames.push(wire_frame(seq, idle));
    frames
}

/// Turns as their frames come, each after a tool call: one that ends on
/// its answer; one a guard warns of after its answer; one interrupted in
/// the middle of its answer.
fn turns() -> [Vec<Frame>; 3] {
    let text = |text: &str| LoopEvent::TextDelta { text: text.into() };
    let guard = LoopEvent::Guard {
        text: "the model repeats itself".into(),
    };
    let ended = || turn_end(StopReason::EndTurn, None);
    [
        turn(vec![
            read_result(false),
            text("done"),
            answer("done"),
            ended(),
        ]),
        turn(vec![
            read_result(false),
            text("done"),
            answer("done"),
            guard,
            ended(),
        ]),
        turn(vec![
            read_result(false),
            text("half"),
            turn_end(StopReason::Aborted, None),
        ]),
    ]
}

/// The screen's rows once `frames` are drawn, the answer as markdown or as
/// it is, and the line prompt opens before frame `at` (past the last:
/// after all of them).
fn the_turn_then_the_prompt(frames: &[Frame], markdown: bool, at: usize) -> Vec<String> {
    let tty = Tty::default();
    let (out, err) = tty.pipes();
    let r = Renderer::new(out, err, false, false).inert_answer();
    let mut r = if markdown {
        r.markdown(|| 80, false)
    } else {
        r
    };
    let (tx, printed) = mpsc::channel();
    let mut prompt = LinePrompt {
        screen: tty.pipes().1,
        printed,
    };
    let mut open = Some(tx);
    for (i, frame) in frames.iter().enumerate() {
        if i == at {
            r.prompt_opens(open.take());
            prompt.opens();
        }
        r.frame(frame, Instant::now());
        prompt.prints();
    }
    if open.is_some() {
        r.prompt_opens(open);
        prompt.opens();
    }
    tty.rows().iter().map(|r| r.trim_end().to_owned()).collect()
}

/// The prompt may open while a turn is drawn: `haest attach` keeps it open
/// while turns run (and opens it again after each line, or on a session
/// in the middle of an answer), and the REPL's has background frames drawn
/// above it. For every turn ([`turns`]), in every order, the answer as
/// markdown or as it is, the screen is the one where the turn was drawn
/// first: the answer set off as a block from the guard's warning or the
/// interrupt under it, the prompt a blank row under the turn's end.
#[test]
fn the_prompt_sits_a_blank_row_under_the_turn_whenever_it_opens() {
    for frames in turns() {
        for markdown in [true, false] {
            let drawn_first = the_turn_then_the_prompt(&frames, markdown, frames.len());
            let n = drawn_first.len();
            assert!(n > 3, "{drawn_first:#?}");
            assert_eq!(drawn_first[n - 2..], ["", "❯"], "{drawn_first:#?}");
            assert!(!drawn_first[n - 3].is_empty(), "{drawn_first:#?}");
            let other: Vec<(usize, Vec<String>)> = (0..frames.len())
                .map(|at| (at, the_turn_then_the_prompt(&frames, markdown, at)))
                .filter(|(_, rows)| *rows != drawn_first)
                .collect();
            assert!(
                other.is_empty(),
                "markdown {markdown}, drawn first: {drawn_first:#?}\nthe prompt opened before frame n: {other:#?}"
            );
        }
    }
}

/// The answer, markdown off, while `haest attach` has its prompt open: the
/// start of a line waits above the prompt for the line's end. The human
/// sends a line meanwhile (the prompt closes, their turn is drawn; with
/// `reopen` the prompt opens again at once, as attach's does), then the
/// answer goes on with `rest` and ends: the screen's rows, and what went
/// to stdout.
fn a_line_cut_by_the_humans_turn(rest: &str, reopen: bool) -> (Vec<String>, String) {
    let tty = Tty::default();
    let mut r = at_a_terminal(&tty, false).inert_answer();
    let (tx, printed) = mpsc::channel();
    let mut prompt = LinePrompt {
        screen: tty.pipes().1,
        printed,
    };
    let text = |text: &str| LoopEvent::TextDelta { text: text.into() };
    r.prompt_opens(Some(tx.clone()));
    prompt.opens();
    r.event(&text("do"), Instant::now());
    prompt.prints();
    // Enter: rustyline ends the prompt's row.
    prompt.screen.write_all(b"steer\n").unwrap();
    r.prompt_closes(Some("steer"));
    if reopen {
        r.prompt_opens(Some(tx));
        prompt.opens();
    }
    r.event(&text(rest), Instant::now());
    prompt.prints();
    r.event(&answer(&format!("do{rest}")), Instant::now());
    prompt.prints();
    let rows = tty.rows().iter().map(|r| r.trim_end().to_owned()).collect();
    (rows, tty.out())
}

/// A line the human sends while the answer streams cuts the answer's line:
/// it goes on after their turn from where it was, whole and in order: on
/// stdout with the rest of the answer, or above the prompt opened again.
#[test]
fn an_answers_line_cut_by_the_humans_turn_goes_on_after_it() {
    let (rows, out) = a_line_cut_by_the_humans_turn("ne", false);
    assert_eq!(rows, ["", "❯ steer", "", "done"]);
    assert_eq!(out, "done\n");
    let (rows, out) = a_line_cut_by_the_humans_turn("", false);
    assert_eq!(rows, ["", "❯ steer", "", "do"]);
    assert_eq!(out, "do\n");
    let (rows, _) = a_line_cut_by_the_humans_turn("ne", true);
    assert_eq!(rows, ["", "❯ steer", "", "done", "❯"]);
}

/// Where stderr is no terminal the human's turn is not drawn: the prompt's
/// own line is what shows.
#[test]
fn where_escapes_do_not_show_the_turn_is_not_drawn() {
    let tty = Tty::default();
    let (out, err) = tty.pipes();
    let mut r = Renderer::new(out, err, false, false);
    r.prompt_opens(None);
    r.prompt_closes(Some("hi"));
    r.echo("hi");
    assert_eq!(tty.err(), "");
}
