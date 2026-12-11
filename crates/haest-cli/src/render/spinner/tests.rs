mod compact;
mod stop;

use haest::{LoopEvent, StopReason, UserMessage};
use serde_json::Value;

use crate::render::{
    Level,
    held::tests::{ask_frame, asking},
    screen::{Shown, Tty},
    status::tests::{bash, calling, model_start},
    tests::{tool_result, turn_end},
};

fn user(text: &str) -> LoopEvent {
    LoopEvent::User {
        message: UserMessage {
            content: text.into(),
            media: vec![],
            nudge: None,
        },
    }
}

/// A turn that narrates, runs `sleep 5` and answers, ended `stop`.
fn a_turn(stop: StopReason) -> Vec<LoopEvent> {
    let sleep = bash("s", "sleep 5");
    vec![
        user("run it"),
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

/// `evs` at a terminal, the spinner `on`: one a second, with a tick
/// between each, and a line from elsewhere (a subagent's, a job's) in the
/// middle.
fn shown(on: bool, evs: &[LoopEvent]) -> Tty {
    let mut s = Shown::new(false, true, on);
    for (n, ev) in (0..).zip(evs) {
        s.show(n * 1000, ev.clone());
        s.tick(n * 1000 + 700);
        if n == evs.len() as u64 / 2 {
            s.r.notice(Level::Info, "job b1 exited");
            s.tick(n * 1000 + 800);
        }
    }
    s.tty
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
    let mut s = Shown::new(false, true, true);
    assert!(s.show(0, model_start()), "it spins on");
    let thinking = s.tty.rows();
    assert_eq!(thinking.len(), 1, "{thinking:?}");

    let sleep = bash("s", "sleep 5");
    s.show(1000, calling(std::slice::from_ref(&sleep)));
    s.tick(13_000);
    let rows = s.tty.rows();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(
        rows[0].contains("Bash sleep 5") && rows[0].contains("12"),
        "{rows:?}"
    );
    assert_ne!(rows, thinking);

    assert!(
        s.show(14_000, tool_result(sleep, false)),
        "the turn works on"
    );
    let result = s.tty.rows();
    assert!(
        result.iter().any(|r| r.contains("sleep 5")) && result.last().unwrap().ends_with('x'),
        "the result's block, nothing below: {result:?}"
    );
    s.show(14_050, model_start());
    s.show(14_100, LoopEvent::TextDelta { text: "do".into() });
    assert!(!s.tick(14_200), "the answer streams");
    let rows = s.tty.rows();
    assert_eq!(rows[..result.len()], result[..], "{rows:?}");
    assert_eq!(rows.last().map(String::as_str), Some("do"), "{rows:?}");
    assert_eq!(s.tty.out(), "do");
}

/// Work no model call or tool call shows (an automatic compaction before
/// the first call, the hooks between two steps) shows once it lasts, for
/// as long as it has run.
#[test]
fn work_between_the_steps_shows_once_it_lasts() {
    let mut s = Shown::new(false, true, true);
    assert!(s.show(0, user("go on")), "it spins on");
    s.tick(300);
    assert!(s.tty.rows().is_empty(), "a moment: {:?}", s.tty.rows());
    s.tick(20_000);
    let working = s.tty.rows();
    assert_eq!(working.len(), 1, "{working:?}");
    assert!(working[0].contains("20"), "{working:?}");

    s.show(21_000, model_start());
    let thinking = s.tty.rows();
    assert_eq!(thinking.len(), 1, "{thinking:?}");
    assert_ne!(thinking, working);

    let ls = bash("l", "ls");
    s.show(22_000, calling(std::slice::from_ref(&ls)));
    s.show(23_000, tool_result(ls, false));
    s.tick(53_000);
    let rows = s.tty.rows();
    let (work, result) = rows.split_last().unwrap();
    let (blank, result) = result.split_last().unwrap();
    assert!(
        result.last().is_some_and(|r| r.ends_with('x')) && blank.is_empty() && work.contains("30"),
        "the result, then the work: {rows:?}"
    );
}

/// The spinner's row is set off from the block above it by a blank row, as
/// anything after a block is, and the block after it does not add a second.
#[test]
fn the_spinner_keeps_a_blank_row_from_the_block_above() {
    let mut s = Shown::new(false, true, true);
    let ls = bash("l", "ls");
    s.show(0, calling(std::slice::from_ref(&ls)));
    s.show(1000, tool_result(ls, false));
    s.show(2000, model_start());
    let rows = s.tty.rows();
    let n = rows.len();
    assert!(n >= 3, "{rows:?}");
    assert!(rows[n - 3].ends_with('x'), "the block: {rows:?}");
    assert_eq!(rows[n - 2], "", "a blank row: {rows:?}");
    assert!(!rows[n - 1].is_empty(), "the spinner: {rows:?}");

    let cat = bash("c", "cat");
    s.show(3000, calling(std::slice::from_ref(&cat)));
    s.show(4000, tool_result(cat, false));
    let rows = s.tty.rows();
    let blanks = rows
        .windows(2)
        .filter(|w| w[0].is_empty() && w[1].is_empty());
    assert_eq!(blanks.count(), 0, "never two blank rows: {rows:?}");
}

/// A frame that ends what the spinner shows takes it off the screen even
/// when it writes nothing itself (an answer whose first piece is empty).
#[test]
fn a_frame_that_writes_nothing_still_takes_the_spinner_away() {
    let mut s = Shown::new(false, true, true);
    s.show(0, model_start());
    s.tick(3000);
    assert_eq!(s.tty.rows().len(), 1, "{:?}", s.tty.rows());
    let spins = s.show(
        3100,
        LoopEvent::TextDelta {
            text: String::new(),
        },
    );
    assert!(!spins);
    assert!(s.tty.rows().is_empty(), "{:?}", s.tty.rows());
}

/// With --json, stdout is the stream's frames and stderr is silent; where
/// stderr is no terminal, it gets the bytes it gets without the spinner.
#[test]
fn no_spinner_with_json_or_a_stderr_that_is_no_terminal() {
    let mut s = Shown::new(true, true, true);
    for (n, ev) in (0..).zip(a_turn(StopReason::EndTurn)) {
        assert!(!s.show(n * 1000, ev));
        assert!(!s.tick(n * 1000 + 700));
    }
    assert!(s.tty.err().is_empty(), "{:?}", s.tty.err());
    for line in s.tty.out().lines() {
        serde_json::from_str::<Value>(line).unwrap();
    }

    let err = |on| {
        let mut s = Shown::new(false, false, on);
        for (n, ev) in (0..).zip(a_turn(StopReason::EndTurn)) {
            s.show(n * 1000, ev);
            s.tick(n * 1000 + 700);
        }
        s.tty.err()
    };
    assert_eq!(err(true), err(false));
}

/// The open prompt's row is rustyline's: the spinner leaves it when the
/// prompt opens, and is not drawn while it is open.
#[test]
fn no_spinner_while_the_prompt_is_open() {
    let mut s = Shown::new(false, true, true);
    s.show(0, model_start());
    let (tx, rx) = std::sync::mpsc::channel();
    s.r.prompt_opens(Some(tx.into()));
    assert!(s.tty.rows().is_empty(), "{:?}", s.tty.rows());
    let written = s.tty.err().len();
    s.tick(1000);
    assert_eq!(s.tty.err().len(), written);
    assert_eq!(rx.try_iter().count(), 0);
}

/// An open question stays the last thing on the screen: the spinner
/// leaves before it is drawn, and is not drawn below it.
#[test]
fn an_open_question_stays_the_last_thing_on_the_screen() {
    let mut s = Shown::new(false, true, true);
    s.show(0, model_start());
    s.show(100, calling(&[bash("r", "rm -rf build")]));
    let _drawn = asking(&mut s.r, 3, "Allow Bash? ");
    s.r.show_frame(&ask_frame(3, "Allow Bash? "), s.at(200));
    s.tick(3000);
    assert_eq!(s.tty.rows(), ["Allow Bash? "]);
}

/// A stream that ends mid-turn (haest quits) leaves no spinner behind.
#[test]
fn a_stream_that_ends_mid_turn_leaves_no_spinner() {
    let mut s = Shown::new(false, true, true);
    s.show(0, model_start());
    s.r.ended();
    assert!(!s.tick(1000));
    assert!(s.tty.rows().is_empty(), "{:?}", s.tty.rows());
}
