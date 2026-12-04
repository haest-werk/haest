use haest::{
    AssistantMessage, AssistantPart, StopReason, ToolCall,
    wire::{Envelope, JobInfo, Snapshot, State},
};
use serde_json::json;

use super::*;
use crate::render::tests::{loop_frame, wire_frame};

/// The row as the renderer feeds it: each frame, then the turn as the
/// renderer's own `TurnStatus` has it after the frame.
#[derive(Default)]
struct Fed {
    row: StatusRow,
    turn: TurnStatus,
}

impl Fed {
    fn on(&mut self, frame: &Frame, now: Instant) -> bool {
        if let Body::Loop(ev) = &frame.body
            && frame.path.is_main()
        {
            self.turn.on(ev, now);
        }
        self.row.on(frame, &self.turn)
    }
}

fn text(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

/// The numbers a row shows, in order.
fn counts(row: &str) -> Vec<u64> {
    row.split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse().ok())
        .collect()
}

fn bash(command: &str) -> ToolCall {
    ToolCall {
        id: "c1".into(),
        name: "Bash".into(),
        input: json!({ "command": command }).as_object().cloned().unwrap(),
    }
}

/// The model's name has no digit, so the counts a row shows are the row's.
const MODEL: &str = "acme:big-model";

fn status(queued: usize) -> Outbound {
    Outbound::Status(Snapshot {
        state: State::Running,
        session: "s".into(),
        model_spec: MODEL.into(),
        queued,
        ..Snapshot::default()
    })
}

fn subagent(seq: u64, id: &str, body: Outbound) -> Frame {
    Envelope {
        path: Path::subagent(id),
        ..wire_frame(seq, body)
    }
}

/// The row says what the running turn does as its frames come (the tool
/// that runs), and once the turn ends, what it spent; the model it talks
/// to stays.
#[test]
fn the_row_follows_the_turn_from_its_tool_call_to_its_spend() {
    let now = Instant::now();
    let mut fed = Fed::default();
    assert!(fed.on(&wire_frame(1, status(0)), now));
    assert!(text(&fed.row.line(now, 0, 200)).contains(MODEL));

    let start = LoopEvent::ToolCallStart {
        id: "c1".into(),
        name: "Bash".into(),
    };
    assert!(fed.on(&loop_frame(2, start), now));
    assert!(fed.row.ticking(), "a turn runs: its clock moves");
    let mut message = AssistantMessage::start("p", "m");
    message
        .content
        .push(AssistantPart::ToolCall(bash("cargo test")));
    message.usage.input = 1200;
    message.usage.output = 34;
    assert!(fed.on(&loop_frame(3, LoopEvent::Assistant { message }), now));
    let running = text(&fed.row.line(now, 0, 200));
    assert!(running.contains("cargo test"), "{running}");
    assert!(counts(&running).contains(&1200), "spent so far: {running}");

    let usage = Usage {
        input: 5000,
        output: 60,
        ..Usage::default()
    };
    let end = LoopEvent::TurnEnd {
        stop_reason: StopReason::EndTurn,
        usage,
        duration_ms: 1,
        error: None,
        limit: None,
    };
    assert!(fed.on(&loop_frame(4, end), now));
    assert!(!fed.row.ticking());
    let after = text(&fed.row.line(now, 0, 200));
    assert!(!after.contains("cargo test"), "{after}");
    assert!(counts(&after).starts_with(&[5000, 60]), "{after}");
    assert!(after.contains(MODEL), "{after}");
}

/// What waits (the stream's queue and the lines typed meanwhile), the jobs
/// and the subagents running are counted, and each goes when it is over.
#[test]
fn the_row_counts_what_waits_and_what_runs_beside_the_turn() {
    let now = Instant::now();
    let mut fed = Fed::default();
    fed.on(&wire_frame(1, status(2)), now);
    let jobs = Outbound::Jobs {
        running: vec![JobInfo::new("b1", "sleep 9", "wait")],
    };
    assert!(fed.on(&wire_frame(2, jobs), now));
    let started = |seq, id: &str| {
        let body = Outbound::SubagentStarted {
            name: id.to_string(),
            parent: "main".into(),
            description: "look".into(),
        };
        subagent(seq, id, body)
    };
    assert!(fed.on(&started(3, "a1"), now));
    assert!(fed.on(&started(4, "a2"), now));
    // 2 queued + 1 typed, 1 job, 2 subagents.
    assert_eq!(counts(&text(&fed.row.line(now, 1, 200))), [3, 1, 2]);

    let stopped = subagent(5, "a1", Outbound::SubagentStopped { ok: true });
    assert!(fed.on(&stopped, now));
    assert!(fed.on(&wire_frame(6, Outbound::Jobs { running: vec![] }), now));
    assert!(fed.on(&wire_frame(7, status(0)), now));
    assert_eq!(counts(&text(&fed.row.line(now, 0, 200))), [1]);
    // The same again changes nothing.
    assert!(!fed.on(&wire_frame(8, status(0)), now));
}

/// A narrow terminal gets a row that fits it, and what the turn does is
/// the last thing left out.
#[test]
fn a_narrow_row_keeps_what_the_turn_does() {
    let now = Instant::now();
    let mut fed = Fed::default();
    fed.on(&wire_frame(1, status(4)), now);
    let start = LoopEvent::ToolCallStart {
        id: "c1".into(),
        name: "Bash".into(),
    };
    fed.on(&loop_frame(2, start), now);
    for width in [20, 30, 60] {
        let shown = text(&fed.row.line(now, 0, width));
        assert!(shown.width() <= usize::from(width), "{width}: {shown}");
        assert!(shown.contains("Bash"), "{width}: {shown}");
    }
    let wide = text(&fed.row.line(now, 0, 200));
    assert!(wide.contains(MODEL) && counts(&wide).contains(&4));
}

/// While no turn runs, the row names the key for a new line in the
/// composer that works at every terminal, tmux with no extended keys too
/// (Shift+Enter is Enter there); it is the first thing a narrow row drops
/// after the model, and a running turn's row has no room for it.
#[test]
fn between_turns_the_row_names_the_key_for_a_new_line() {
    let now = Instant::now();
    let mut fed = Fed::default();
    fed.on(&wire_frame(1, status(0)), now);
    assert!(text(&fed.row.line(now, 0, 80)).contains("Ctrl+J new line"));
    let start = LoopEvent::ToolCallStart {
        id: "c1".into(),
        name: "Bash".into(),
    };
    fed.on(&loop_frame(2, start), now);
    assert!(!text(&fed.row.line(now, 0, 80)).contains("Ctrl+J"));
}
