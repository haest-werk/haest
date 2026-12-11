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

/// A `Bash` call, shown as `summary`.
fn tool(summary: &str) -> Doing {
    let name = "Bash".into();
    let summary = summary.into();
    Doing::Tool { name, summary }
}

fn working_since(since: Instant) -> Option<Phase> {
    let doing = Doing::Working;
    Some(Phase { doing, since })
}

/// A turn works from its input on; a step goes thinking, then the tool call
/// as the model writes it, then each call of the batch in order, timed from
/// the batch's start, then the turn works on until the next step; the
/// turn's end leaves nothing.
#[test]
fn a_step_goes_thinking_then_each_tool_call_then_working() {
    let t0 = Instant::now();
    let at = |s: u64| t0 + Duration::from_secs(s);
    let mut status = TurnStatus::default();
    let input = LoopEvent::User {
        message: haest::UserMessage {
            content: "go".into(),
            media: vec![],
            nudge: None,
        },
    };
    status.on(&input, at(0));
    assert_eq!(status.phase(), working_since(at(0)).as_ref());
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
    assert_eq!(
        status.phase(),
        working_since(at(10)).as_ref(),
        "between steps"
    );
    status.on(&input, at(11));
    let steered = working_since(at(10));
    assert_eq!(status.phase(), steered.as_ref(), "steering: it works on");

    status.on(&model_start(), at(12));
    status.on(&LoopEvent::TextDelta { text: "ok".into() }, at(13));
    assert_eq!(status.phase().map(|p| &p.doing), Some(&Doing::Answering));
    status.on(&calling(&[]), at(14));
    assert_eq!(status.phase(), working_since(at(14)).as_ref(), "the hooks");
    status.on(&turn_end(StopReason::EndTurn, None), at(15));
    assert_eq!(status.phase(), None);
}

/// A failed model call runs no tool: the turn works on, nothing is shown
/// running.
#[test]
fn a_failed_answer_runs_nothing() {
    let mut status = TurnStatus::default();
    let LoopEvent::Assistant { mut message } = calling(&[bash("a", "ls")]) else {
        unreachable!("calling makes an answer")
    };
    message.error_message = Some("503".into());
    let now = Instant::now();
    status.on(&LoopEvent::Assistant { message }, now);
    assert_eq!(status.phase(), working_since(now).as_ref());
}

/// The human's /compact: a `compacting` status starts a phase timed from
/// the frame's arrival (a repeat keeps that start), and the next status
/// that says anything else ends it. A status never ends a turn's own
/// phase: those follow the turn's events.
#[test]
fn a_compacting_status_is_a_phase_until_a_status_says_otherwise() {
    use haest::wire::State;
    let t0 = Instant::now();
    let at = |s: u64| t0 + Duration::from_secs(s);
    let mut status = TurnStatus::default();
    status.on_state(State::Compacting, at(0));
    status.on_state(State::Compacting, at(3));
    let compacting = Phase {
        doing: Doing::Compacting,
        since: at(0),
    };
    assert_eq!(status.phase(), Some(&compacting));
    status.on_state(State::Idle, at(9));
    assert_eq!(status.phase(), None);

    status.on(&model_start(), at(10));
    status.on_state(State::Running, at(11));
    status.on_state(State::Idle, at(12));
    assert_eq!(status.phase().map(|p| &p.doing), Some(&Doing::Thinking));
}
