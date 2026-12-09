//! [`Body`]: what a session's frames carry, the conversation's events or the
//! wire's own frames, and how the ring treats each.

use haest_core::LoopEvent;
use haest_wire::{Classify, Envelope, FrameKind, Outbound, State};
use serde::{Deserialize, Serialize};

/// One frame of a session's stream: its envelope and its [`Body`].
pub type Frame = Envelope<Body>;

/// What a session's frame carries. On the wire both kinds are one object with
/// a `type` (the body's fields flattened into the envelope), so a reader tells
/// them apart by `type` alone.
///
/// ```
/// use haest_core::LoopEvent;
/// use haest_session::{Body, Frame};
/// use haest_wire::{Framer, Path};
///
/// let mut framer = Framer::new("s1");
/// let frame: Frame = framer.stamp(Path::main(), Body::Loop(LoopEvent::TextDelta { text: "hi".into() }));
/// let line = serde_json::to_string(&frame)?;
/// let back: Frame = serde_json::from_str(&line)?;
/// assert!(matches!(back.body, Body::Loop(LoopEvent::TextDelta { .. })));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Body {
    /// One of the conversation's events (a subagent's carry its path).
    Loop(LoopEvent),
    /// One of the wire's own frames: notices, status, approvals, subagents,
    /// a connection's hello, gap and reply.
    Wire(Outbound),
}

impl Body {
    /// The event, when this is one.
    pub fn as_loop(&self) -> Option<&LoopEvent> {
        match self {
            Body::Loop(ev) => Some(ev),
            Body::Wire(_) => None,
        }
    }
}

impl From<LoopEvent> for Body {
    fn from(ev: LoopEvent) -> Self {
        Body::Loop(ev)
    }
}

impl From<Outbound> for Body {
    fn from(frame: Outbound) -> Self {
        Body::Wire(frame)
    }
}

/// A model call's streamed pieces go once its answer is in; a `status` that
/// says a turn runs starts the turn the ring keeps whole, its `turn_end` ends it.
impl Classify for Body {
    fn kind(&self) -> FrameKind {
        match self {
            Body::Loop(
                LoopEvent::TextDelta { .. }
                | LoopEvent::ThinkingDelta { .. }
                | LoopEvent::ToolCallStart { .. },
            ) => FrameKind::Delta,
            // A job's output is not the conversation's: live only, never
            // kept, so a chatty job neither grows a running turn nor pushes
            // the last turn out. Its job hub keeps what the model reads.
            Body::Wire(Outbound::JobOutput { .. }) => FrameKind::Live,
            // `tool_call_shown` is `Other`: a peer that catches up is told how
            // each call is drawn, before the answer that holds it.
            Body::Loop(LoopEvent::Assistant { .. }) => FrameKind::Answer,
            Body::Loop(LoopEvent::TurnEnd { .. }) => FrameKind::TurnEnd,
            Body::Wire(Outbound::Status(s)) if s.state == State::Running => FrameKind::TurnStart,
            _ => FrameKind::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use haest_core::{StopReason, TurnOutcome, Usage, testing::text_answer};
    use haest_wire::{Framer, Path};

    use super::*;

    /// An `assistant` frame with a part a newer haest added is kept, the
    /// part left out: a peer that skipped it lost the whole answer.
    #[test]
    fn an_answer_with_a_part_this_haest_does_not_know_is_kept() {
        let said = LoopEvent::Assistant {
            message: text_answer("hello"),
        };
        let frame = Framer::new("s1").stamp(Path::main(), Body::Loop(said));
        let mut line = serde_json::to_value(&frame).unwrap();
        let hologram = serde_json::json!({"type": "hologram", "frames": 3});
        line["message"]["content"]
            .as_array_mut()
            .unwrap()
            .push(hologram);
        let back = serde_json::from_value::<Frame>(line).map(|f| f.body);
        assert!(
            matches!(
                &back,
                Ok(Body::Loop(LoopEvent::Assistant { message })) if *message == text_answer("hello")
            ),
            "{back:?}"
        );
    }

    /// A `turn_end` whose stop reason a newer haest added is kept: a peer
    /// that skipped it would wait on that turn for good.
    #[test]
    fn a_turn_end_with_a_stop_reason_this_haest_does_not_know_is_kept() {
        let end = TurnOutcome::new(StopReason::EndTurn);
        let end = LoopEvent::turn_end(end, Usage::default(), 9);
        let frame = Framer::new("s1").stamp(Path::main(), Body::Loop(end));
        let mut line = serde_json::to_value(&frame).unwrap();
        line["stopReason"] = "paused".into();
        let back = serde_json::from_value::<Frame>(line).map(|f| f.body);
        assert!(
            matches!(
                back,
                Ok(Body::Loop(LoopEvent::TurnEnd {
                    stop_reason: StopReason::Error,
                    ..
                }))
            ),
            "{back:?}"
        );
    }

    #[test]
    fn a_panel_receives_needs_input_in_the_turn_end_frame() {
        let mut end = TurnOutcome::new(StopReason::EndTurn);
        end.end_status = Some(haest_core::EndTurnStatus::NeedsInput);
        let event = LoopEvent::turn_end(end.clone(), Usage::default(), 9);
        let frame = Framer::new("s1").stamp(Path::main(), Body::Loop(event));
        let mut wire = serde_json::to_value(frame).unwrap();
        assert_eq!(wire["endStatus"], "needs_input");
        assert!(wire.get("endedWithoutEndTurn").is_none());
        let back: Frame = serde_json::from_value(wire.clone()).unwrap();
        let Body::Loop(event) = back.body else {
            panic!("expected a loop event")
        };
        assert_eq!(event.to_turn_outcome(), Some(end));

        wire["endStatus"] = "future_status".into();
        let back: Frame = serde_json::from_value(wire).unwrap();
        let Body::Loop(event) = back.body else {
            panic!("expected a loop event")
        };
        assert_eq!(
            event.to_turn_outcome(),
            Some(TurnOutcome::new(StopReason::EndTurn))
        );
    }

    /// Only a `running` status starts the turn the ring keeps whole: a
    /// compaction between turns is no turn, and must not push the last
    /// one out of the ring.
    #[test]
    fn a_compacting_status_starts_no_turn() {
        let status = |state| {
            let mut s = haest_wire::Snapshot::default();
            s.state = state;
            Body::Wire(Outbound::Status(s)).kind()
        };
        assert_eq!(status(State::Running), FrameKind::TurnStart);
        assert_eq!(status(State::Compacting), FrameKind::Other);
    }
}
