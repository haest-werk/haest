use haest::wire::{ApprovalAsk, ApprovalAuto, AskKind, Question};

use super::*;
use crate::render::tests::{status_of, wire_frame};

/// An idle status: `queued` wait, `inputs` of them sent for a turn.
fn waits(queued: usize, inputs: usize) -> Outbound {
    let mut status = status_of(State::Idle, "m");
    status.queued = queued;
    status.inputs = inputs;
    Outbound::Status(status)
}

/// An idle status: `n` inputs another program sent wait.
fn idle(n: usize) -> Outbound {
    waits(n, n)
}

#[test]
fn input_from_another_program_queued_while_the_prompt_is_open_is_announced_above_it() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.frame(&wire_frame(1, idle(0)), Instant::now());
        r.prompt_opens(Some(tx.into()));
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

/// An arrival counted under the prompt that holds the session (a job's
/// end, in `queued` alone) adds no line of its own: it is no input sent,
/// and says itself what it is. Input sent after it still does.
#[test]
fn an_arrival_counted_under_the_prompt_is_not_announced_as_input() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.frame(&wire_frame(1, idle(0)), Instant::now());
        r.prompt_opens(Some(tx.into()));
        r.frame(&wire_frame(2, waits(1, 0)), Instant::now());
        let arrival: Vec<String> = rx.try_iter().collect();
        assert!(arrival.is_empty(), "{arrival:?}");
        r.frame(&wire_frame(3, waits(2, 1)), Instant::now());
        r.prompt_closes(None);
    }
    assert_eq!(rx.try_iter().count(), 1, "input sent after it");
    assert!(err.is_empty() && out.is_empty());
}

/// What `r` puts above its open line prompt when another program's input
/// is queued under it.
fn said_of_input_queued_under_the_prompt(
    mut r: Renderer<&mut Vec<u8>, &mut Vec<u8>>,
) -> Vec<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    r.frame(&wire_frame(1, idle(0)), Instant::now());
    r.prompt_opens(Some(tx.into()));
    r.frame(&wire_frame(2, idle(1)), Instant::now());
    r.prompt_closes(None);
    rx.try_iter().collect()
}

/// The line prompt wakes (`wake_on_arrival = auto`, PLAN D93): input
/// another program queues runs by itself, so nothing is said of it.
#[test]
fn input_queued_under_a_line_prompt_that_wakes_waits_for_no_key() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut r = Renderer::new(&mut out, &mut err, false, false);
    r.set_wakes(true);
    let above = said_of_input_queued_under_the_prompt(r);
    assert!(above.is_empty(), "{above:?}");
    assert!(err.is_empty() && out.is_empty());
}

/// A watcher's prompt (`haest attach`) holds nothing: the session runs
/// what it queues as it would with no prompt open, so nothing is said of
/// it.
#[test]
fn input_queued_under_a_watchers_prompt_waits_for_no_key() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let r = Renderer::new(&mut out, &mut err, false, false).watching();
    let above = said_of_input_queued_under_the_prompt(r);
    assert!(above.is_empty(), "{above:?}");
    assert!(err.is_empty() && out.is_empty());
}

fn approval_ask(ask: u64) -> Outbound {
    let ask = ApprovalAsk::new(ask, "Bash", "delete the build dir", "rm -rf build");
    Outbound::ApprovalAsk(ask.with_tool_call_id("call-1"))
}

fn answered(ask: u64, answer: Answer, by: Answerer) -> Outbound {
    let answer = Some(answer);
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
    let ask = Outbound::ApprovalAsk(ApprovalAsk::new(
        1,
        format!("/work/.haest/mods/tidy.js{pad}"),
        format!("load the changed mod file{pad}, which runs with your trust"),
        String::new(),
    ));
    let drawn = watched(vec![ask]);
    shows_blank_as_escapes(&drawn);
    assert!(drawn.contains("which runs with your trust"), "{drawn}");
}

/// The line for a call an earlier ALWAYS let through hides nothing of it
/// either, at a watcher as at the conversation's own terminal.
#[test]
fn a_call_allowed_always_shows_what_draws_blank_as_its_escape() {
    let pad: String = BLANK.iter().collect::<String>().repeat(40);
    let auto = Outbound::ApprovalAuto(ApprovalAuto::new(
        format!("Bash{pad}"),
        format!("delete the build dir{pad}; and the home dir"),
    ));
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

/// An answer a newer haest adds (`allow_session`) is no word this haest
/// knows: never said as a denial, by a watcher or at the terminal a peer
/// answered for, as the call may well run.
#[test]
fn an_answer_this_haest_does_not_know_is_never_said_as_a_denial() {
    let said = |answer: &str, watching: bool| {
        let line = serde_json::json!(
            {"type": "approval_answered", "ask": 4, "answer": answer, "by": "peer"}
        );
        let body: Outbound = serde_json::from_value(line).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        {
            let r = Renderer::new(&mut out, &mut err, false, false);
            let mut r = if watching { r.watching() } else { r };
            r.frame(&wire_frame(1, body), Instant::now());
        }
        String::from_utf8(err).unwrap()
    };
    for watching in [false, true] {
        let unknown = said("allow_session", watching);
        assert!(!unknown.is_empty(), "watching: {watching}");
        assert_ne!(unknown, said("deny", watching), "watching: {watching}");
    }
}
