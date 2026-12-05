use haest::wire::{AskKind, Question};

use super::*;
use crate::render::tests::{status_of, wire_frame};

fn idle(queued: usize) -> Outbound {
    let mut status = status_of(State::Idle, "m");
    status.queued = queued;
    Outbound::Status(status)
}

#[test]
fn input_from_another_program_queued_while_the_prompt_is_open_is_announced_above_it() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.frame(&wire_frame(1, idle(0)), Instant::now());
        r.prompt_opens(Some(tx));
        r.frame(&wire_frame(2, idle(1)), Instant::now());
        // Already said: the same count again says nothing.
        r.frame(&wire_frame(3, idle(1)), Instant::now());
        r.prompt_closes(None);
        // Not prompting: the turn about to run shows itself.
        r.frame(&wire_frame(4, idle(2)), Instant::now());
    }
    let above: Vec<String> = rx.try_iter().collect();
    assert_eq!(above.len(), 1, "{above:?}");
    assert!(above[0].contains("press Enter"), "{above:?}");
    assert!(err.is_empty() && out.is_empty());
}

fn approval_ask(ask: u64) -> Outbound {
    Outbound::ApprovalAsk {
        ask,
        tool_name: "Bash".into(),
        tool_call_id: Some("call-1".into()),
        description: "delete the build dir".into(),
        preview: "rm -rf build".into(),
        key: None,
    }
}

fn answered(ask: u64, answer: Answer, by: Answerer) -> Outbound {
    Outbound::ApprovalAnswered { ask, answer, by }
}

#[test]
fn an_approval_ask_and_its_ending_are_lines_for_a_watcher() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false).watching();
        r.frame(&wire_frame(1, approval_ask(3)), Instant::now());
        // The terminal's own question on the same ask: said already.
        let twin = Question::new("Allow Bash? [y]es / [a]lways / [N]o: ", AskKind::Permission);
        let twin = Outbound::Ask(twin.with_approval(3));
        r.frame(&wire_frame(2, twin), Instant::now());
        r.frame(
            &wire_frame(3, Outbound::ApprovalWithdrawn { ask: 3 }),
            Instant::now(),
        );
        r.frame(&wire_frame(4, approval_ask(4)), Instant::now());
        r.frame(
            &wire_frame(5, answered(4, Answer::Deny, Answerer::Terminal)),
            Instant::now(),
        );
        r.frame(&wire_frame(6, approval_ask(5)), Instant::now());
        r.frame(
            &wire_frame(7, answered(5, Answer::Allow, Answerer::Peer)),
            Instant::now(),
        );
    }
    let err = String::from_utf8(err).unwrap();
    assert!(
        err.contains("Bash asks for approval: delete the build dir"),
        "{err}"
    );
    assert!(!err.contains("[y]es"), "the question twice: {err}");
    assert!(err.contains("withdrawn"), "{err}");
    assert!(
        err.contains("ask 4 answered at its terminal: deny"),
        "{err}"
    );
    assert!(
        err.contains("ask 5 answered by another program: allow"),
        "{err}"
    );
}

/// What a watcher draws of `frames`, on stderr.
fn watched(frames: Vec<Outbound>) -> String {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false).watching();
        for (seq, frame) in (1..).zip(frames) {
            r.frame(&wire_frame(seq, frame), Instant::now());
        }
    }
    String::from_utf8(err).unwrap()
}

/// Characters a terminal draws as blank cells or as nothing, though they
/// are not whitespace: a Hangul filler and the blank braille pattern.
const BLANK: [char; 2] = ['\u{3164}', '\u{2800}'];

/// `drawn` shows each of [`BLANK`] as its escape, never as it is.
fn shows_blank_as_escapes(drawn: &str) {
    for c in BLANK {
        let escape = c.escape_unicode().to_string();
        assert!(!drawn.contains(c), "{escape} raw in {drawn:?}");
        assert!(drawn.contains(&escape), "{drawn}");
    }
}

/// A watcher's line for an approval ask hides nothing of it, as the
/// conversation's own terminal does not: a character that draws blank
/// shows as its escape, in the tool's name (a mod file's path, for a
/// reload) and in the description.
#[test]
fn a_watchers_approval_ask_shows_what_draws_blank_as_its_escape() {
    let pad: String = BLANK.iter().collect::<String>().repeat(40);
    let ask = Outbound::ApprovalAsk {
        ask: 1,
        tool_name: format!("/work/.haest/mods/tidy.js{pad}"),
        tool_call_id: None,
        description: format!("load the changed mod file{pad}, which runs with your trust"),
        preview: String::new(),
        key: None,
    };
    let drawn = watched(vec![ask]);
    shows_blank_as_escapes(&drawn);
    assert!(drawn.contains("which runs with your trust"), "{drawn}");
}

/// The line for a call an earlier ALWAYS let through hides nothing of it
/// either, at a watcher as at the conversation's own terminal.
#[test]
fn a_call_allowed_always_shows_what_draws_blank_as_its_escape() {
    let pad: String = BLANK.iter().collect::<String>().repeat(40);
    let auto = Outbound::ApprovalAuto {
        tool_name: format!("Bash{pad}"),
        tool_call_id: None,
        description: format!("delete the build dir{pad}; and the home dir"),
        key: None,
    };
    shows_blank_as_escapes(&watched(vec![auto]));
}

/// At the conversation's own terminal an approval ask is the terminal's
/// own question: its frames add no line, except a peer's answer, which
/// says why the question ended.
#[test]
fn at_its_own_terminal_only_a_peers_answer_is_a_line() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.frame(&wire_frame(1, approval_ask(3)), Instant::now());
        r.frame(
            &wire_frame(2, Outbound::ApprovalWithdrawn { ask: 3 }),
            Instant::now(),
        );
        r.frame(&wire_frame(3, approval_ask(4)), Instant::now());
        r.frame(
            &wire_frame(4, answered(4, Answer::Deny, Answerer::Terminal)),
            Instant::now(),
        );
    }
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.frame(&wire_frame(1, approval_ask(5)), Instant::now());
        r.frame(
            &wire_frame(2, answered(5, Answer::Deny, Answerer::Peer)),
            Instant::now(),
        );
    }
    let err = String::from_utf8(err).unwrap();
    assert!(err.contains("Another program denied it."), "{err}");
    assert!(out.is_empty());
}
