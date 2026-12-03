use std::time::Duration;

use haest::{AssistantMessage, AssistantPart, StopReason, ToolCall};
use serde_json::json;

use super::*;
use crate::render::tests::{call, tool_result, turn_end};

/// A model call going out.
pub(crate) fn model_start() -> LoopEvent {
    LoopEvent::ModelStart {
        provider: "p".into(),
        model: "m".into(),
    }
}

/// `Bash <command>`, as call `id`.
pub(crate) fn bash(id: &str, command: &str) -> ToolCall {
    let mut c = call("Bash", json!({ "command": command }));
    c.id = id.into();
    c
}

/// The model's whole answer: these calls, and no text.
pub(crate) fn calling(calls: &[ToolCall]) -> LoopEvent {
    let mut message = AssistantMessage::start("p", "m");
    let calls = calls.iter().cloned().map(AssistantPart::ToolCall);
    message.content.extend(calls);
    LoopEvent::Assistant { message }
}

fn tool(summary: &str) -> Doing {
    Doing::Tool(summary.into())
}

/// A step goes thinking, then the tool call as the model writes it, then
/// each call of the batch in order, timed from the batch's start; the
/// turn's end leaves nothing.
#[test]
fn a_step_goes_thinking_then_each_tool_call_then_nothing() {
    let t0 = Instant::now();
    let at = |s: u64| t0 + Duration::from_secs(s);
    let mut status = TurnStatus::default();
    status.on(&model_start(), at(0));
    status.on(&LoopEvent::ThinkingDelta { text: "hm".into() }, at(2));
    let thinking = Phase {
        doing: Doing::Thinking,
        since: at(0),
    };
    assert_eq!(status.phase(), Some(&thinking));

    let writing = LoopEvent::ToolCallStart {
        id: "a".into(),
        name: "Bash".into(),
    };
    status.on(&writing, at(3));
    assert_eq!(status.phase().map(|p| &p.doing), Some(&tool("Bash")));

    let (a, b) = (bash("a", "run a"), bash("b", "run b"));
    status.on(&calling(&[a.clone(), b.clone()]), at(5));
    let running = |summary| Phase {
        doing: tool(summary),
        since: at(5),
    };
    assert_eq!(status.phase(), Some(&running("Bash run a")));
    status.on(&tool_result(a, false), at(9));
    assert_eq!(status.phase(), Some(&running("Bash run b")));
    status.on(&tool_result(b, false), at(10));
    assert_eq!(status.phase(), None, "between steps");

    status.on(&model_start(), at(11));
    status.on(&LoopEvent::TextDelta { text: "ok".into() }, at(12));
    assert_eq!(status.phase().map(|p| &p.doing), Some(&Doing::Answering));
    status.on(&turn_end(StopReason::EndTurn, None), at(13));
    assert_eq!(status.phase(), None);
}

/// A failed model call runs no tool: nothing is shown running.
#[test]
fn a_failed_answer_runs_nothing() {
    let mut status = TurnStatus::default();
    let LoopEvent::Assistant { mut message } = calling(&[bash("a", "ls")]) else {
        unreachable!("calling makes an answer")
    };
    message.error_message = Some("503".into());
    status.on(&LoopEvent::Assistant { message }, Instant::now());
    assert_eq!(status.phase(), None);
}
