//! The reduction, frame by frame: what each view gets from a stream.

use haest::core::{
    LoopEvent, TurnOutcome,
    messages::{
        AssistantMessage, AssistantPart, Message, StopReason, ToolCall, ToolResultMessage, Usage,
        UserMessage,
    },
    remedy::Limit,
    tool::ToolOutput,
};
use haest::session::{Body, Frame};
use haest::wire::{
    Access, Answer, Answerer, ApprovalAsk, ApprovalAuto, AskKind, Envelope, Level, Outbound, Path,
    Question, Snapshot, State, SubagentStarted, WIRE_V,
};
use serde_json::json;

use super::*;

/// A stream frame: `seq`, at `ts`, about `path`.
fn frame(seq: u64, ts: u64, path: Path, body: impl Into<Body>) -> Frame {
    Envelope {
        v: WIRE_V,
        sid: "s1".into(),
        seq,
        ts,
        path,
        msg: None,
        body: body.into(),
    }
}

fn main_path() -> Path {
    Path::main()
}

fn user(text: &str) -> LoopEvent {
    LoopEvent::User {
        message: UserMessage {
            content: text.into(),
            media: Vec::new(),
            nudge: None,
        },
    }
}

fn model_start() -> LoopEvent {
    LoopEvent::ModelStart {
        provider: "p".into(),
        model: "m".into(),
    }
}

fn call(id: &str, name: &str, input: serde_json::Value) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        input: input.as_object().cloned().unwrap_or_default(),
    }
}

fn answer(parts: Vec<AssistantPart>, usage: Usage) -> LoopEvent {
    let mut message = AssistantMessage::start("p", "m");
    message.content = parts;
    message.usage = usage;
    if message.tool_calls().next().is_some() {
        message.stop_reason = StopReason::ToolUse;
    }
    LoopEvent::Assistant { message }
}

fn text(t: &str) -> AssistantPart {
    AssistantPart::text(t)
}

fn thinking(t: &str) -> AssistantPart {
    AssistantPart::Thinking {
        thinking: t.into(),
        signature: None,
        redacted: None,
    }
}

fn result(c: &ToolCall, content: &str, error: bool, ms: u64) -> LoopEvent {
    let mut output = ToolOutput::text(content);
    output.is_error = error;
    LoopEvent::ToolResult {
        call: c.clone(),
        message: ToolResultMessage {
            tool_call_id: c.id.clone(),
            tool_name: c.name.clone(),
            content: content.into(),
            is_error: error,
            media: Vec::new(),
        },
        output,
        duration_ms: ms,
    }
}

fn turn_end() -> LoopEvent {
    LoopEvent::turn_end(TurnOutcome::new(StopReason::EndTurn), Usage::default(), 0)
}

/// A turn end the cap `limit` stopped, with its stop text: `max_tokens`,
/// as a turn cap's or the budget's is, and as the model's own output limit
/// ends one ([`cut_off`]).
fn stopped(limit: Limit) -> LoopEvent {
    let end = TurnOutcome::error(StopReason::MaxTokens, "Turn stopped: capped.").with_limit(limit);
    LoopEvent::turn_end(end, Usage::default(), 0)
}

/// A turn end the model's own output limit cut: `max_tokens`, no limit.
fn cut_off() -> LoopEvent {
    LoopEvent::turn_end(TurnOutcome::new(StopReason::MaxTokens), Usage::default(), 0)
}

fn usage(input: u64, read: u64, write: u64) -> Usage {
    Usage::default()
        .with_input(input)
        .with_output(10)
        .with_cache_read(read)
        .with_cache_write(write)
}

fn kinds(s: &Stream) -> Vec<&ItemKind> {
    s.items.iter().map(|i| &i.kind).collect()
}

fn session() -> SessionModel {
    let mut s = SessionModel::new("s1", Access::Command);
    s.conn = Conn::Live;
    s
}

/// Applies `events` on main, seq 1.. and ts 1000 + 100 per frame.
fn feed(s: &mut SessionModel, events: Vec<LoopEvent>) {
    for ev in events {
        let seq = s.last_seq + 1;
        s.apply(&frame(seq, 1000 + 100 * seq, main_path(), ev));
    }
}

mod agents;
mod approvals;
mod escapes;
mod previews;
mod session;
mod stream;
mod stream_text;
mod timeline;
