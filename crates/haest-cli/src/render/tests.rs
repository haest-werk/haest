mod above;
mod answers;
mod earlier;
mod envelope;
mod refused;
mod turn_end;
mod watching;

use std::time::Instant;

use haest::{
    AssistantMessage, LoopEvent, StopReason, ToolCall, ToolOutput, ToolResultMessage, Usage,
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

pub(crate) fn turn_end(stop_reason: StopReason, error: Option<&str>) -> LoopEvent {
    let end = match error {
        Some(error) => haest::TurnOutcome::error(stop_reason, error),
        None => haest::TurnOutcome::new(stop_reason),
    };
    LoopEvent::turn_end(end, Usage::default(), 1)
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
    message.content.push(haest::AssistantPart::text(text));
    LoopEvent::Assistant { message }
}
