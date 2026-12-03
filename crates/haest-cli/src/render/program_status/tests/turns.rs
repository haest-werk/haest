//! The renderer tells the terminal what each turn does, from the events it
//! shows anyway.

use std::time::{Duration, Instant};

use haest::UserMessage;

use super::*;
use crate::render::{held::tests::ask_frame, tests::loop_frame};

/// A renderer at a terminal (stderr a terminal, the spinner on) whose
/// status goes to `to`, and the screen it writes on.
fn terminal(to: Option<Target>) -> (Tty, Renderer<Pipe, Pipe>) {
    let tty = Tty::default();
    let (out, err) = tty.pipes();
    let r = Renderer::new(out, err, false, true)
        .inert_answer()
        .with_spinner(true)
        .with_program_status(to);
    (tty, r)
}

fn user() -> LoopEvent {
    LoopEvent::User {
        message: UserMessage {
            content: "run it".into(),
            media: vec![],
        },
    }
}

fn text(text: &str) -> LoopEvent {
    LoopEvent::TextDelta { text: text.into() }
}

/// A turn that thinks, narrates, runs `sleep 5`, answers, ended `stop`.
fn a_turn(stop: StopReason, error: Option<&str>) -> Vec<LoopEvent> {
    let sleep = bash("s", "sleep 5");
    vec![
        user(),
        model_start(),
        LoopEvent::ThinkingDelta { text: "hm".into() },
        LoopEvent::ThinkingDelta { text: "m".into() },
        text("Let me "),
        text("run it."),
        LoopEvent::ToolCallStart {
            id: "s".into(),
            name: "Bash".into(),
        },
        calling(std::slice::from_ref(&sleep)),
        tool_result(sleep, false),
        model_start(),
        text("done"),
        calling(&[]),
        turn_end(stop, error),
    ]
}

/// `evs` shown 300 ms apart, the spinner ticking every 80 ms between them
/// (`ticks`) or never.
fn shown(evs: &[LoopEvent], ticks: bool) -> String {
    let (tty, mut r) = terminal(Some(ghostty()));
    let t0 = Instant::now();
    for (n, ev) in (0..).zip(evs) {
        let at = t0 + Duration::from_millis(n * 300);
        r.show_frame(&loop_frame(n + 1, ev.clone()), at);
        for tick in (1..4).filter(|_| ticks) {
            r.tick(at + Duration::from_millis(tick * 80));
        }
    }
    tty.err()
}

/// A turn is `working` from its input to its end, `done` once it answered;
/// a phase is reported once when it starts, whatever streams or the
/// spinner draws meanwhile; the bar is up for the turn.
#[test]
fn a_turn_reports_each_phase_once_then_its_end() {
    let err = shown(&a_turn(StopReason::EndTurn, None), true);
    let seen = reports(&err);
    let (end, working) = seen.split_last().unwrap();
    assert_eq!(end.state(), "done");
    assert!(working.iter().all(|r| r.state() == "working"), "{seen:?}");
    let says: Vec<&str> = working.iter().filter_map(|r| r.msg.as_deref()).collect();
    assert_eq!(says.len(), working.len(), "each says what the turn does");
    assert!(
        says.windows(2).all(|w| w[0] != w[1]),
        "a phase twice: {says:?}"
    );
    assert!(
        says.iter().any(|s| s.contains("sleep 5")),
        "the call that runs: {says:?}"
    );
    assert_eq!(
        err.matches("\x1b]7501").count(),
        shown(&a_turn(StopReason::EndTurn, None), false)
            .matches("\x1b]7501")
            .count(),
        "a spinner tick reports nothing"
    );
    assert_eq!(bars(&err), ["3", "0"]);
}

/// An interrupted turn, and a durable turn that waits, leave the human at
/// rest (`idle`); a failed one is an `error` that says why.
#[test]
fn a_turn_ends_done_idle_or_error_as_it_ended() {
    let ends = [
        (StopReason::Aborted, None, "idle"),
        (StopReason::Waiting, None, "idle"),
        (StopReason::Error, Some("over budget"), "error"),
        (StopReason::MaxTokens, Some("max_turn_usd"), "error"),
        (StopReason::Refusal, None, "error"),
    ];
    for (stop, error, said) in ends {
        let err = shown(&a_turn(stop, error), false);
        let seen = reports(&err);
        let last = seen.last().unwrap();
        assert_eq!(last.state(), said, "{stop:?}");
        if said == "error" {
            assert!(last.msg.is_some(), "an error says why: {stop:?}");
        }
        assert_eq!(bars(&err).last().map(String::as_str), Some("0"), "{stop:?}");
    }
}

/// While the terminal's own question waits, the status is `blocked` with
/// what it asks, whatever the turn does meanwhile; answered, the turn
/// works on. Asked once the turn is over, the human is at rest after.
#[test]
fn an_approval_is_blocked_until_it_is_answered() {
    let (tty, mut r) = terminal(Some(ghostty()));
    let now = Instant::now();
    let question = "  rm -rf build\nAllow Bash? delete it\n[y]es / [a]lways / [N]o: ";
    let rm = bash("r", "rm -rf build");
    for (seq, ev) in (1..).zip([user(), model_start(), calling(std::slice::from_ref(&rm))]) {
        r.show_frame(&loop_frame(seq, ev), now);
    }
    let _drawn = asking(&mut r, 4, question);
    r.show_frame(&ask_frame(4, question), now);
    // The turn's phase changes meanwhile: the question still waits.
    r.show_frame(&loop_frame(5, model_start()), now);
    r.answered(true);
    r.show_frame(&loop_frame(6, tool_result(rm, false)), now);
    r.show_frame(&loop_frame(7, turn_end(StopReason::EndTurn, None)), now);
    let _drawn = asking(&mut r, 8, question);
    r.show_frame(&ask_frame(8, question), now);
    r.answered(true);
    let err = tty.err();
    let seen = states(&err);
    let blocked = seen.iter().position(|s| s == "blocked:permission").unwrap();
    assert_eq!(
        seen[blocked + 1],
        "working",
        "answered, the turn works on: {seen:?}"
    );
    assert_eq!(
        &seen[seen.len() - 3..],
        ["done", "blocked:permission", "idle"]
    );
    let asked = &reports(&err)[blocked];
    assert_eq!(asked.msg.as_deref().map(|m| m.contains('\n')), Some(false));
}

/// With --json the stream is the program's, and with no terminal to tell
/// (or `term_status = off`) nothing is: not a byte of a report anywhere.
#[test]
fn json_or_no_terminal_reports_nothing() {
    for (json, to) in [(true, Some(ghostty())), (false, None)] {
        let tty = Tty::default();
        let (out, err) = tty.pipes();
        let mut r = Renderer::new(out, err, json, true).with_program_status(to);
        for (seq, ev) in (1..).zip(a_turn(StopReason::EndTurn, None)) {
            r.show_frame(&loop_frame(seq, ev), Instant::now());
        }
        r.exit_status(Exit::Finished);
        assert!(
            oscs(&tty.out()).is_empty() && oscs(&tty.err()).is_empty(),
            "json {json}"
        );
    }
}
