use std::time::{Duration, Instant};

use haest::{LoopEvent, StopReason};
use serde_json::Value;

use crate::render::{
    Renderer,
    screen::Tty,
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

fn shown(json: bool, evs: &[LoopEvent]) -> Tty {
    let tty = Tty::default();
    let (out, err) = tty.pipes();
    let mut r = Renderer::new(out, err, json, true).inert_answer();
    r.set_spinner(true);
    for ev in evs {
        r.event(ev);
        r.tick(Instant::now());
    }
    tty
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
/// whole line at a time, like every other line.
#[test]
fn while_the_prompt_is_open_the_thinking_goes_above_it_in_whole_lines() {
    let tty = Tty::default();
    let (out, err) = tty.pipes();
    let (tx, rx) = std::sync::mpsc::channel();
    let mut r = Renderer::new(out, err, false, false);
    r.set_above(Some(tx));
    for ev in [
        thought("one "),
        thought("line\ntwo"),
        thought(" lines"),
        text("ok"),
    ] {
        r.event(&ev);
    }
    let above: Vec<String> = rx.try_iter().collect();
    let one = above.iter().position(|l| l == "one line");
    let two = above.iter().position(|l| l == "two lines");
    assert!(one.is_some() && one < two, "{above:?}");
    assert!(tty.err().is_empty() && tty.out().is_empty());
}

/// A thought that pauses gives the spinner back on the row below it; when
/// it goes on, its text takes that row, and nothing of the spinner stays.
#[test]
fn a_thought_that_pauses_gives_the_spinner_back_below_it() {
    let tty = Tty::default();
    let (out, err) = tty.pipes();
    let mut r = Renderer::new(out, err, false, true).inert_answer();
    r.set_spinner(true);
    r.event(&model_start());
    r.event(&thought("Hmm, let me"));
    r.tick(Instant::now());
    let streaming = tty.rows();
    r.tick(Instant::now() + Duration::from_secs(5));
    let paused = tty.rows();
    assert_eq!(paused.len(), streaming.len() + 1, "{paused:?}");
    assert_eq!(paused[..streaming.len()], streaming[..]);
    let spinner = paused.last().unwrap().clone();

    r.event(&thought("see."));
    r.event(&text("ok"));
    r.event(&turn_end(StopReason::EndTurn, None));
    let rows = tty.rows();
    assert!(!rows.contains(&spinner), "{rows:?}");
    assert!(rows.iter().any(|r| r == "see."), "{rows:?}");
    assert_eq!(rows.last().map(String::as_str), Some("ok"));
}
