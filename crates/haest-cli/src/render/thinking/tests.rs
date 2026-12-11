use std::time::Instant;

use haest::{LoopEvent, StopReason};
use serde_json::Value;

use crate::render::{
    Renderer,
    screen::{Shown, Tty},
    status::tests::{calling, model_start},
    tests::turn_end,
};

fn thought(text: &str) -> LoopEvent {
    LoopEvent::ThinkingDelta { text: text.into() }
}

fn text(text: &str) -> LoopEvent {
    LoopEvent::TextDelta { text: text.into() }
}

/// A turn that thinks in two pieces, then answers `3`.
fn a_thinking_turn() -> Vec<LoopEvent> {
    vec![
        model_start(),
        thought("Count the r's in strawberry: "),
        thought("st-r-awbe-r-r-y, three.\n"),
        text("3"),
        calling(&[]),
        turn_end(StopReason::EndTurn, None),
    ]
}

/// `evs` at a terminal with the spinner, 100 ms apart.
fn shown(json: bool, evs: &[LoopEvent]) -> Tty {
    let mut s = Shown::new(json, true, true);
    for (n, ev) in (0..).zip(evs) {
        s.show(n * 100, ev.clone());
    }
    s.tty
}

/// The thinking streams to stderr, never to stdout, and ends before the
/// answer, which starts a row of its own.
#[test]
fn thinking_goes_to_stderr_and_never_to_stdout() {
    let tty = shown(false, &a_thinking_turn());
    assert_eq!(tty.out(), "3\n");
    let rows = tty.rows();
    let thought = rows
        .iter()
        .position(|r| r.contains("Count the r's in strawberry: st-r-awbe-r-r-y, three."));
    let answer = rows.iter().position(|r| r == "3");
    assert!(thought.is_some() && answer.is_some(), "{rows:?}");
    assert!(thought < answer, "{rows:?}");
}

/// With --json the thinking is in its frames and nowhere else.
#[test]
fn json_has_the_thinking_in_its_frames_only() {
    let turn = a_thinking_turn();
    let tty = shown(true, &turn);
    assert!(tty.err().is_empty(), "{:?}", tty.err());
    let frames: Vec<Value> = tty
        .out()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(frames.len(), turn.len());
    let thinking = frames.iter().filter(|f| f["type"] == "thinking_delta");
    assert_eq!(thinking.count(), 2);
}

/// A provider that hides the thinking text sends its block empty: the
/// screen is the one with no thinking at all.
#[test]
fn an_empty_thought_shows_nothing() {
    let with_empty = [model_start(), thought(""), text("3"), calling(&[])];
    let without = [model_start(), text("3"), calling(&[])];
    assert_eq!(
        shown(false, &with_empty).rows(),
        shown(false, &without).rows()
    );
}

/// While the prompt is open (`haest attach`), the thinking goes above it a
/// whole row at a time, like every other line: its header, then its rows
/// set in under it.
#[test]
fn while_the_prompt_is_open_the_thinking_goes_above_it_in_whole_lines() {
    let tty = Tty::default();
    let (out, err) = tty.pipes();
    let (tx, rx) = std::sync::mpsc::channel();
    let mut r = Renderer::new(out, err, false, false);
    r.prompt_opens(Some(tx.into()));
    for ev in [
        thought("one "),
        thought("line\ntwo"),
        thought(" lines"),
        text("ok"),
    ] {
        r.event(&ev, Instant::now());
    }
    let above: Vec<String> = rx.try_iter().collect();
    let header = above.iter().position(|l| l == "∴ Thinking");
    let one = above.iter().position(|l| l == "  one line");
    let two = above.iter().position(|l| l == "  two lines");
    assert!(header.is_some() && header < one && one < two, "{above:?}");
    assert!(tty.err().is_empty() && tty.out().is_empty());
}

/// A thought is a block: a blank row and its header before it, its rows
/// set in under the header, a blank row after it. A row shows once it is
/// whole; until then the spinner keeps the row below, and nothing of the
/// spinner stays.
#[test]
fn a_thought_is_a_block_of_whole_rows_under_its_header() {
    let mut s = Shown::new(false, true, true);
    s.show(0, model_start());
    s.show(100, thought("Hmm, let me "));
    s.tick(500);
    let paused = s.tty.rows();
    assert_eq!(paused[paused.len() - 2], "∴ Thinking", "{paused:?}");
    let spinner = paused.last().unwrap().clone();
    assert!(spinner.contains("thinking"), "{paused:?}");

    s.show(600, thought("see.\nThen two."));
    s.show(700, text("ok"));
    s.show(800, turn_end(StopReason::EndTurn, None));
    let rows = s.tty.rows();
    let header = rows.iter().position(|r| r == "∴ Thinking").unwrap();
    assert_eq!(rows[header - 1], "", "{rows:?}");
    assert_eq!(
        rows[header + 1..header + 4],
        ["  Hmm, let me see.", "  Then two.", ""],
        "{rows:?}"
    );
    assert!(!rows.contains(&spinner), "{rows:?}");
    assert_eq!(rows.last().map(String::as_str), Some("ok"));
}

/// A long thought folds into rows under its indent, as an answer's rows
/// sit under its bullet: each starts at the indent and fits the screen.
#[test]
fn a_long_thought_folds_under_its_indent() {
    let mut s = Shown::new(false, false, false);
    s.show(0, thought(&"word ".repeat(40)));
    s.show(1, text("ok"));
    let rows = s.tty.rows();
    let thought: Vec<&String> = rows.iter().filter(|r| r.starts_with("  word")).collect();
    assert!(thought.len() > 1, "{rows:?}");
    assert!(thought.iter().all(|r| r.chars().count() <= 80), "{rows:?}");
}
