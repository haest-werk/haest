use super::*;
use crate::testing::{text_answer, tool_answer};

/// A sink that keeps the numbers it was told.
#[derive(Default)]
struct Numbers(Vec<Option<u64>>);

impl EventSink for Numbers {
    fn emit(&mut self, _ev: LoopEvent) {
        self.0.push(None);
    }
    fn emit_numbered(&mut self, _ev: LoopEvent, number: u64) {
        self.0.push(Some(number));
    }
}

/// A sink that reads no numbers takes a numbered event as a plain one;
/// the loop's own wrapper hands the number on to one that does.
#[test]
fn a_numbered_event_reaches_a_plain_sink_and_keeps_its_number_through_forward() {
    let mut plain = Vec::new();
    plain.emit_numbered(LoopEvent::Guard { text: "g".into() }, 3);
    assert!(matches!(plain[..], [LoopEvent::Guard { .. }]));

    let mut numbers = Numbers::default();
    Forward(&mut numbers).emit_numbered(LoopEvent::Guard { text: "g".into() }, 3);
    Forward(&mut numbers).emit(LoopEvent::Guard { text: "g".into() });
    assert_eq!(numbers.0, [Some(3), None]);
}

/// What `--json` writes, a Rust program reads back as the same event.
#[test]
fn every_event_reads_back_from_its_json_line() {
    let call = tool_answer(&[("c1", "Read", serde_json::json!({"path": "/a"}))]);
    let call = call.tool_calls().next().unwrap().clone();
    let events = [
        LoopEvent::User {
            message: UserMessage {
                content: "hi".into(),
                media: Vec::new(),
            },
        },
        LoopEvent::ModelStart {
            provider: "p".into(),
            model: "m".into(),
        },
        LoopEvent::TextDelta { text: "t".into() },
        LoopEvent::ThinkingDelta { text: "r".into() },
        LoopEvent::ToolCallStart {
            id: "c1".into(),
            name: "Read".into(),
        },
        LoopEvent::Assistant {
            message: text_answer("done"),
        },
        LoopEvent::ToolResult {
            call: call.clone(),
            message: ToolResultMessage {
                tool_call_id: call.id.clone(),
                tool_name: call.name.clone(),
                content: "content".into(),
                is_error: false,
                media: Vec::new(),
            },
            output: ToolOutput::text("content"),
            duration_ms: 3,
        },
        LoopEvent::Guard { text: "g".into() },
        LoopEvent::TurnEnd {
            stop_reason: StopReason::EndTurn,
            usage: Usage::default(),
            duration_ms: 9,
            error: None,
            limit: None,
        },
        LoopEvent::TurnEnd {
            stop_reason: StopReason::MaxTokens,
            usage: Usage::default(),
            duration_ms: 9,
            error: Some("40 model calls".into()),
            limit: Some(Limit::TurnSteps(40)),
        },
    ];
    for ev in events {
        let line = serde_json::to_string(&ev).unwrap();
        let back: LoopEvent = serde_json::from_str(&line).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), line);
    }
}
