use std::time::{Duration, Instant};

use haest::{LoopEvent, StopReason};
use serde_json::Value;

use crate::render::{
    Level, Renderer,
    held::tests::{ask_frame, asking},
    screen::{Pipe, Tty},
    status::tests::{bash, calling, model_start},
    tests::{tool_result, turn_end},
};

/// A renderer writing to `tty`: `json` mode, stderr a terminal or not
/// (`color`), the spinner setting `on`.
fn renderer(tty: &Tty, json: bool, color: bool, on: bool) -> Renderer<Pipe, Pipe> {
    let (out, err) = tty.pipes();
    let mut r = Renderer::new(out, err, json, color).inert_answer();
    r.set_spinner(on);
    r
}

/// A turn that narrates, runs `sleep 5` and answers, ended `stop`.
fn a_turn(stop: StopReason) -> Vec<LoopEvent> {
    let sleep = bash("s", "sleep 5");
    vec![
        model_start(),
        LoopEvent::TextDelta {
            text: "Let me run it.".into(),
        },
        LoopEvent::ToolCallStart {
            id: "s".into(),
            name: "Bash".into(),
        },
        calling(std::slice::from_ref(&sleep)),
        tool_result(sleep, false),
        model_start(),
        LoopEvent::TextDelta {
            text: "done".into(),
        },
        calling(&[]),
        turn_end(stop, None),
    ]
}

/// `evs` at a terminal, the spinner `on`, a tick after each event and a
/// line from elsewhere (a subagent's, a job's) in the middle.
fn shown(on: bool, evs: &[LoopEvent]) -> Tty {
    let tty = Tty::default();
    let mut r = renderer(&tty, false, true, on);
    for (n, ev) in evs.iter().enumerate() {
        r.event(ev);
        r.tick(Instant::now());
        if n == evs.len() / 2 {
            r.notice(Level::Info, "job b1 exited");
            r.tick(Instant::now());
        }
    }
    tty
}

/// Every line lands on a row of its own and nothing of the spinner stays:
/// once the turn is over (or stopped, or failed) the screen is the one a
/// terminal without it shows.
#[test]
fn once_the_turn_ends_the_screen_is_what_it_is_without_the_spinner() {
    for stop in [StopReason::EndTurn, StopReason::Aborted, StopReason::Error] {
        let turn = a_turn(stop);
        assert_eq!(shown(true, &turn).rows(), shown(false, &turn).rows());
    }
}

/// While a turn works, its last row says what it does and for how long;
/// the answer, as it streams, has no row below it.
#[test]
fn while_a_turn_works_the_last_row_says_what_it_does() {
    let tty = Tty::default();
    let mut r = renderer(&tty, false, true, true);
    r.event(&model_start());
    assert!(r.tick(Instant::now()), "it spins on");
    let thinking = tty.rows();
    assert_eq!(thinking.len(), 1, "{thinking:?}");

    let sleep = bash("s", "sleep 5");
    r.event(&calling(std::slice::from_ref(&sleep)));
    r.tick(Instant::now() + Duration::from_secs(12));
    let rows = tty.rows();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(
        rows[0].contains("Bash sleep 5") && rows[0].contains("12"),
        "{rows:?}"
    );
    assert_ne!(rows, thinking);

    r.event(&tool_result(sleep, false));
    assert!(!r.tick(Instant::now()), "between steps: nothing to show");
    let result = tty.rows();
    r.event(&model_start());
    r.event(&LoopEvent::TextDelta { text: "do".into() });
    assert!(!r.tick(Instant::now()), "the answer streams");
    assert_eq!(tty.rows().len(), result.len() + 1, "{:?}", tty.rows());
    assert_eq!(tty.out(), "do");
}

/// With --json, stdout is the stream's frames and stderr is silent; where
/// stderr is no terminal, it gets the bytes it gets without the spinner.
#[test]
fn no_spinner_with_json_or_a_stderr_that_is_no_terminal() {
    let tty = Tty::default();
    let mut r = renderer(&tty, true, true, true);
    for ev in a_turn(StopReason::EndTurn) {
        r.event(&ev);
        assert!(!r.tick(Instant::now()));
    }
    assert!(tty.err().is_empty(), "{:?}", tty.err());
    for line in tty.out().lines() {
        serde_json::from_str::<Value>(line).unwrap();
    }

    let err = |on| {
        let tty = Tty::default();
        let mut r = renderer(&tty, false, false, on);
        for ev in a_turn(StopReason::EndTurn) {
            r.event(&ev);
            r.tick(Instant::now());
        }
        tty.err()
    };
    assert_eq!(err(true), err(false));
}

/// The open prompt's row is rustyline's: the spinner leaves it when the
/// prompt opens, and is not drawn while it is open.
#[test]
fn no_spinner_while_the_prompt_is_open() {
    let tty = Tty::default();
    let mut r = renderer(&tty, false, true, true);
    r.event(&model_start());
    r.tick(Instant::now());
    let (tx, rx) = std::sync::mpsc::channel();
    r.set_above(Some(tx));
    assert!(tty.rows().is_empty(), "{:?}", tty.rows());
    let written = tty.err().len();
    r.tick(Instant::now());
    assert_eq!(tty.err().len(), written);
    assert_eq!(rx.try_iter().count(), 0);
}

/// An open question stays the last thing on the screen: the spinner
/// leaves before it is drawn, and is not drawn below it.
#[test]
fn an_open_question_stays_the_last_thing_on_the_screen() {
    let tty = Tty::default();
    let mut r = renderer(&tty, false, true, true);
    r.event(&model_start());
    r.event(&calling(&[bash("r", "rm -rf build")]));
    r.tick(Instant::now());
    let _drawn = asking(&mut r, 1, "Allow Bash? ");
    r.frame(&ask_frame(1, "Allow Bash? "));
    r.tick(Instant::now());
    r.tick(Instant::now() + Duration::from_secs(3));
    assert_eq!(tty.rows(), ["Allow Bash? "]);
}

/// A stream that ends mid-turn (haest quits) leaves no spinner behind.
#[test]
fn a_stream_that_ends_mid_turn_leaves_no_spinner() {
    let tty = Tty::default();
    let mut r = renderer(&tty, false, true, true);
    r.event(&model_start());
    r.tick(Instant::now());
    r.ended();
    assert!(!r.tick(Instant::now()));
    assert!(tty.rows().is_empty(), "{:?}", tty.rows());
}
