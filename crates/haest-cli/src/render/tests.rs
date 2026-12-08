mod above;
mod earlier;
mod refused;

use std::time::Instant;

use haest::{
    AssistantMessage, ErrorKind, LoopEvent, StopReason, ToolCall, ToolOutput, ToolResultMessage,
    Usage,
    core::remedy::Limit,
    session::{Body, Frame},
    wire::Outbound,
};
use serde_json::{Value, json};

use super::*;

pub(super) fn call(name: &str, input: Value) -> ToolCall {
    ToolCall {
        id: "c".into(),
        name: name.into(),
        input: input.as_object().cloned().unwrap(),
    }
}

/// `Read src/a.rs`, done in 3 ms; failed or not.
pub(crate) fn read_result(is_error: bool) -> LoopEvent {
    tool_result(
        call("Read", json!({"path": "src/a.rs", "limit": 5})),
        is_error,
    )
}

/// `call`'s result, done in 3 ms; failed or not.
pub(super) fn tool_result(call: ToolCall, is_error: bool) -> LoopEvent {
    let mut output = ToolOutput::text("x");
    output.is_error = is_error;
    LoopEvent::ToolResult {
        message: ToolResultMessage {
            tool_call_id: "c".into(),
            tool_name: call.name.clone(),
            content: "x".into(),
            is_error,
            media: vec![],
        },
        call,
        output,
        duration_ms: 3,
    }
}

pub(super) fn render(json: bool, evs: &[LoopEvent]) -> (String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, json, false);
        evs.iter().for_each(|e| r.event(e, Instant::now()));
    }
    (
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

#[test]
fn the_answer_goes_to_stdout_and_the_work_to_stderr() {
    let hello = LoopEvent::TextDelta {
        text: "Hello".into(),
    };
    let (out, err) = render(false, &[hello, read_result(false)]);
    assert_eq!(out, "Hello\n");
    assert!(err.contains("Read") && err.contains("src/a.rs"), "{err}");
}

pub(crate) fn turn_end(stop_reason: StopReason, error: Option<&str>) -> LoopEvent {
    let end = match error {
        Some(error) => haest::TurnOutcome::error(stop_reason, error),
        None => haest::TurnOutcome::new(stop_reason),
    };
    LoopEvent::turn_end(end, Usage::default(), 1)
}

/// A turn that declared a status the person must act on says so at its
/// end; a plain complete, and a plain end, stay quiet. The model's answer
/// is untouched.
#[test]
fn an_end_needing_attention_is_shown_at_the_turn_end() {
    let (_, err) = render(false, &[turn_end(StopReason::EndTurn, None)]);
    for quiet in [
        "Turn blocked",
        "Turn needs input",
        "Turn ended without a complete EndTurn call",
    ] {
        assert!(!err.contains(quiet), "{err}");
    }

    let mut implicit = haest::TurnOutcome::new(StopReason::EndTurn);
    implicit.ended_without_end_turn = true;
    let mut blocked = haest::TurnOutcome::new(StopReason::EndTurn);
    blocked.end_status = Some(haest::EndTurnStatus::Blocked);
    let mut needs_input = haest::TurnOutcome::new(StopReason::EndTurn);
    needs_input.end_status = Some(haest::EndTurnStatus::NeedsInput);
    for (outcome, want) in [
        (implicit, "Turn ended without a complete EndTurn call."),
        (blocked, "Turn blocked: the agent cannot proceed."),
        (
            needs_input,
            "Turn needs input: the agent is waiting on you.",
        ),
    ] {
        let end = LoopEvent::turn_end(outcome, Usage::default(), 1);
        let (out, err) = render(false, &[end]);
        assert_eq!(out, "");
        assert!(err.lines().any(|line| line == want), "{err}");
    }
}

/// A failed turn says why, once: a failed model call through its message,
/// anything else (a hook's refusal, a turn that could not start) at its end.
#[test]
fn a_failed_turn_shows_its_error_once() {
    let (_, err) = render(false, &[turn_end(StopReason::Error, Some("over budget"))]);
    assert!(err.contains("over budget"), "{err}");

    let mut failed = AssistantMessage::start("p", "m");
    failed.stop_reason = StopReason::Error;
    failed.error_message = Some("503 from the provider".into());
    let evs = [
        LoopEvent::Assistant { message: failed },
        turn_end(StopReason::Error, Some("503 from the provider")),
    ];
    let (_, err) = render(false, &evs);
    assert_eq!(err.matches("503 from the provider").count(), 1, "{err}");
}

/// The stop text of a turn end [`capped`] makes.
const STOP: &str = "Turn stopped: capped.";

/// A turn end the cap `limit` stopped, its stop text [`STOP`].
fn capped(limit: Limit) -> LoopEvent {
    let end = haest::TurnOutcome::error(StopReason::MaxTokens, STOP).with_limit(limit);
    LoopEvent::turn_end(end, Usage::default(), 1)
}

/// A turn a cap stopped shows its stop text as it is, as haest-acp and
/// haest-gui do: haest's text already says the turn stopped and why, so
/// nothing is wrapped around it. A failed turn's error still says it failed.
#[test]
fn a_stop_text_is_shown_as_it_is() {
    let (_, err) = render(false, &[capped(Limit::TurnSteps(3))]);
    assert!(err.lines().any(|l| l == STOP), "{err}");

    let failed = "503 from the provider";
    let (_, err) = render(false, &[turn_end(StopReason::Error, Some(failed))]);
    assert!(
        err.lines().any(|l| l.contains(failed) && l != failed),
        "{err}"
    );
}

/// An interrupted turn shows no text its end carries (a provider's echo of
/// the cut), as haest-acp shows none: the human knows they stopped it.
#[test]
fn an_interrupted_turn_shows_no_stop_text() {
    let echo = "the stream was closed";
    let (_, err) = render(false, &[turn_end(StopReason::Aborted, Some(echo))]);
    assert!(!err.contains(echo), "{err}");
}

/// A turn a turn cap stopped tells the human how to go on (the agent's own
/// stop text does not: a subagent's is its parent's result); another stop
/// does not.
#[test]
fn a_turn_a_turn_cap_stopped_says_a_message_goes_on() {
    let stopped = |limit| render(false, &[capped(limit)]).1;
    let hint = "Post a message to continue; the turn caps reset each turn.";
    assert!(stopped(Limit::TurnSteps(3)).contains(hint));
    assert!(!stopped(Limit::RequestTokens(9)).contains(hint));
}

/// A failed model call says what to do about it when its kind says: a spent
/// key limit is said to be one, not a rate limit.
#[test]
fn a_failed_call_of_a_known_kind_says_what_to_do() {
    let failed = |kind| {
        let mut m = AssistantMessage::start("p", "m");
        m.stop_reason = StopReason::Error;
        m.error_message = Some("402 spent".into());
        m.error_kind = kind;
        let (_, err) = render(false, &[LoopEvent::Assistant { message: m }]);
        err
    };
    let spent = failed(Some(ErrorKind::PaymentRequired));
    assert!(spent.contains("402 spent"), "{spent}");
    assert!(spent.contains("No credit to spend"), "{spent}");
    assert!(spent.contains("credit"), "{spent}");
    let unknown = failed(None);
    assert!(
        unknown.contains("402 spent") && !unknown.contains("credit"),
        "{unknown}"
    );
}

/// Every `--json` line is in the wire's envelope, one stream numbered from 1,
/// and keeps every field it had before: a reader of the old lines still works.
#[test]
fn every_json_line_carries_the_envelope_and_keeps_its_old_fields() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, true, false);
        r.event(&LoopEvent::TextDelta { text: "a".into() }, Instant::now());
        r.notice(Level::Warning, "budget at half");
        r.event(&turn_end(StopReason::EndTurn, None), Instant::now());
    }
    let lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3);
    let sid = lines[0]["sid"].as_str().unwrap().to_string();
    assert!(!sid.is_empty());
    for (n, line) in lines.iter().enumerate() {
        assert_eq!(line["v"], haest::wire::WIRE_V, "{line}");
        assert_eq!(line["sid"], sid.as_str(), "{line}");
        assert_eq!(line["seq"], n as u64 + 1, "{line}");
        assert!(line["ts"].as_u64().is_some_and(|t| t > 0), "{line}");
        assert_eq!(line["path"], json!(["main"]), "{line}");
    }
    assert_eq!(
        (&lines[0]["type"], &lines[0]["text"]),
        (&json!("text_delta"), &json!("a"))
    );
    assert_eq!(
        (&lines[1]["type"], &lines[1]["level"], &lines[1]["text"]),
        (
            &json!("notice"),
            &json!("warning"),
            &json!("budget at half")
        )
    );
    assert_eq!(lines[2]["stopReason"], "end_turn");
    // A Rust reader gets the event back from its line.
    let back: haest::wire::Envelope<LoopEvent> = serde_json::from_value(lines[2].clone()).unwrap();
    assert!(matches!(back.body, LoopEvent::TurnEnd { .. }));
    assert!(err.is_empty());
}

pub(crate) fn wire_frame(seq: u64, body: Outbound) -> Frame {
    main_frame(seq, Body::Wire(body))
}

/// A status of session `s` talking to `model_spec`, `state`; the rest at
/// their defaults, for a test to set what it is about.
pub(crate) fn status_of(state: haest::wire::State, model_spec: &str) -> haest::wire::Snapshot {
    let mut status = haest::wire::Snapshot::default();
    status.state = state;
    status.session = "s".into();
    status.model_spec = model_spec.into();
    status
}

/// Frame `seq` of the stream: `ev` of the conversation's own turn.
pub(crate) fn loop_frame(seq: u64, ev: LoopEvent) -> Frame {
    main_frame(seq, Body::Loop(ev))
}

fn main_frame(seq: u64, body: Body) -> Frame {
    haest::wire::Envelope {
        v: 1,
        sid: "s".into(),
        seq,
        ts: 0,
        path: Path::main(),
        msg: None,
        body,
    }
}

pub(crate) fn answer(text: &str) -> LoopEvent {
    let mut message = AssistantMessage::start("p", "m");
    message
        .content
        .push(haest::AssistantPart::Text { text: text.into() });
    LoopEvent::Assistant { message }
}

#[test]
fn an_answer_whose_pieces_were_not_seen_is_written_whole_and_a_streamed_one_once() {
    // Replayed from the ring: the pieces were folded into the answer.
    let (out, _) = render(
        false,
        &[answer("from the ring"), turn_end(StopReason::EndTurn, None)],
    );
    assert_eq!(out, "from the ring\n");
    // Streamed: the pieces were the answer; it is not written again.
    let piece = LoopEvent::TextDelta {
        text: "live".into(),
    };
    let (out, _) = render(
        false,
        &[piece, answer("live"), turn_end(StopReason::EndTurn, None)],
    );
    assert_eq!(out, "live\n");
}

#[test]
fn a_watcher_sees_the_input_a_terminal_does_not_echo() {
    let user = LoopEvent::User {
        message: haest::UserMessage {
            content: "fix the test".into(),
            media: vec![],
        },
    };
    let (_, err) = render(false, std::slice::from_ref(&user));
    assert!(err.is_empty(), "the human typed it: {err}");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    Renderer::new(&mut out, &mut err, false, false)
        .watching()
        .event(&user, Instant::now());
    assert_eq!(String::from_utf8(err).unwrap(), "❯ fix the test\n");
}

/// Another terminal's answer to an ANVIL block reaches a watcher as the
/// block it answered, not as the frame and the tag the model reads.
#[test]
fn a_watcher_sees_an_anvil_answer_as_the_block_it_answered() {
    let stamp = "<stamp block=\"env\" kind=\"choice\" value=\"prod\" label=\"Production\">I picked Production.</stamp>";
    let user = LoopEvent::User {
        message: haest::UserMessage {
            content: crate::anvil::tests::sent(stamp),
            media: vec![],
        },
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    Renderer::new(&mut out, &mut err, false, false)
        .watching()
        .event(&user, Instant::now());
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "❯ answered env: I picked Production.\n"
    );
}

/// A turn a hook kept going answers twice with no tool between: each answer
/// starts its own line, never glued to the end of the one before.
#[test]
fn two_answers_in_one_turn_are_two_lines() {
    let answer = |text: &str| {
        let mut m = AssistantMessage::start("p", "m");
        m.content
            .push(haest::AssistantPart::Text { text: text.into() });
        m
    };
    let evs = [
        LoopEvent::TextDelta {
            text: "Done.".into(),
        },
        LoopEvent::Assistant {
            message: answer("Done."),
        },
        LoopEvent::TextDelta {
            text: "No tests here.".into(),
        },
        LoopEvent::Assistant {
            message: answer("No tests here."),
        },
        turn_end(StopReason::EndTurn, None),
    ];
    let (out, _) = render(false, &evs);
    assert_eq!(out, "Done.\nNo tests here.\n");
}
