//! A turn drawn while the line prompt opens and closes over it, as
//! `haest attach` keeps it open while turns run: the screen is the one
//! where the turn was drawn first, and a line the human sends cuts the
//! answer's line only until their turn is drawn.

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
    let mut open = Some(tx.into());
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
    r.prompt_opens(Some(tx.clone().into()));
    prompt.opens();
    r.event(&text("do"), Instant::now());
    prompt.prints();
    // Enter: rustyline ends the prompt's row.
    prompt.screen.write_all(b"steer\n").unwrap();
    r.prompt_closes(Some("steer"));
    if reopen {
        r.prompt_opens(Some(tx.into()));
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
