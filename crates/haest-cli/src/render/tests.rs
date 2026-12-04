use haest::{
    AssistantMessage, ToolCall, ToolOutput, ToolResultMessage,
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
    assert!(err.contains("Read src/a.rs"));
}

pub(super) fn turn_end(stop_reason: StopReason, error: Option<&str>) -> LoopEvent {
    LoopEvent::TurnEnd {
        stop_reason,
        usage: Usage::default(),
        duration_ms: 1,
        error: error.map(Into::into),
        limit: None,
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

/// Every `--json` line is in the wire's envelope, one stream numbered from 1,
/// and keeps every field it had before: a reader of the old lines still works.
#[test]
fn every_json_line_carries_the_envelope_and_keeps_its_old_fields() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, true, false);
        r.event(&LoopEvent::TextDelta { text: "a".into() }, Instant::now());
        r.notice(Level::Warning, "budget at half");
        r.ask("Allow Bash?");
        r.event(&turn_end(StopReason::EndTurn, None), Instant::now());
    }
    let lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 4);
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
    assert_eq!(
        (&lines[2]["type"], &lines[2]["text"]),
        (&json!("ask"), &json!("Allow Bash?"))
    );
    assert_eq!(lines[3]["stopReason"], "end_turn");
    // A Rust reader gets the event back from its line.
    let back: haest::wire::Envelope<LoopEvent> = serde_json::from_value(lines[3].clone()).unwrap();
    assert!(matches!(back.body, LoopEvent::TurnEnd { .. }));
    assert!(err.is_empty());
}

#[test]
fn while_the_prompt_is_open_a_notice_goes_above_it_and_after_it_back_to_stderr() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.set_above(Some(tx));
        assert!(r.prompting());
        r.notice(Level::Info, "job b1 exited");
        r.set_above(None);
        assert!(!r.prompting());
        r.notice(Level::Info, "after");
    }
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), ["job b1 exited"]);
    assert_eq!(String::from_utf8(err).unwrap(), "after\n");
    assert!(out.is_empty());
}

/// `haest attach` keeps the prompt open while a turn runs: the answer goes
/// above it a whole line at a time, never onto the line being typed, and
/// what is left of it once it ends.
#[test]
fn while_the_prompt_is_open_the_answer_goes_above_it_line_by_line() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.set_above(Some(tx));
        for text in ["first ", "line\nsecond", " line"] {
            r.event(&LoopEvent::TextDelta { text: text.into() }, Instant::now());
        }
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), ["first line"]);
        r.event(&answer("first line\nsecond line"), Instant::now());
    }
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), ["second line"]);
    assert!(out.is_empty(), "{}", String::from_utf8_lossy(&out));
    assert!(err.is_empty());
}

/// A watcher that types into the conversation (`haest attach`) does not
/// see its own line twice; another terminal's input is still shown.
#[test]
fn a_watcher_does_not_echo_its_own_line_but_shows_anothers() {
    let user = |text: &str| LoopEvent::User {
        message: haest::UserMessage {
            content: text.into(),
            media: vec![],
        },
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false).watching();
        r.sent("mine");
        r.event(&user("theirs"), Instant::now());
        r.event(&user("mine"), Instant::now());
        // A slash command's input is what it expanded to.
        r.sent("/review a.rs");
        r.event(&user("Review a.rs carefully."), Instant::now());
        r.event(&user("mine"), Instant::now());
    }
    assert_eq!(String::from_utf8(err).unwrap(), "> theirs\n> mine\n");
}

#[test]
fn a_notice_falls_back_to_stderr_when_the_printer_is_gone() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    drop(rx);
    let mut r = Renderer::new(&mut out, &mut err, false, false);
    r.set_above(Some(tx));
    r.notice(Level::Info, "still heard");
    drop(r);
    assert_eq!(String::from_utf8(err).unwrap(), "still heard\n");
}

pub(crate) fn wire_frame(seq: u64, body: Outbound) -> Frame {
    main_frame(seq, Body::Wire(body))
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

fn answer(text: &str) -> LoopEvent {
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
    assert_eq!(String::from_utf8(err).unwrap(), "> fix the test\n");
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
        "> answered env: I picked Production.\n"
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
