//! The turn's end in the TUI's transcript.

use haest::{StopReason, Usage, wire::State};

use super::*;
use crate::render::tests::{loop_frame, status_of, wire_frame};

/// In the TUI the turn's end goes into the transcript with what the turn
/// spent, as the line mode's does: the status row's figures are the next
/// turn's once it starts, and the transcript keeps each turn's.
#[test]
fn in_the_tui_the_turn_end_keeps_what_it_spent() {
    let (tx, mut handoffs) = mpsc::unbounded_channel();
    let mut renderer = Renderer::new(std::io::sink(), std::io::sink(), false, true);
    renderer.set_pane(Some(PaneHandle::new(tx)));
    let usage = Usage::default().with_input(1_200).with_output(34);
    let end = LoopEvent::TurnEnd {
        stop_reason: StopReason::EndTurn,
        usage: usage.clone(),
        duration_ms: 4_200,
        error: None,
        limit: None,
    };
    let now = std::time::Instant::now();
    renderer.frame(&loop_frame(1, end), now);
    let idle = status_of(State::Idle, "acme:big-model");
    renderer.frame(&wire_frame(2, Outbound::Status(idle)), now);
    let mut lines = Vec::new();
    while let Ok(handoff) = handoffs.try_recv() {
        if let Handoff::Line(_, text) = handoff {
            lines.push(text);
        }
    }
    let spent = render::cost_line(&usage, None);
    let ended = |l: &String| l.contains("4.2s") && l.contains(&spent);
    assert!(lines.iter().any(ended), "{spent} in {lines:?}");
}
