//! The explicit-end policy inside a step: a sole `EndTurn` ends the turn
//! (or the host's hook, or steering, keeps it going), a mixed one is
//! rejected, and a text-only answer is sent back with a fixed nudge.

use super::Turn;
use crate::{
    agent::{Agent, hooks::settle},
    events::{END_TURN, TurnOutcome},
    messages::{AssistantMessage, StopReason, ToolCall},
    tool::ToolOutput,
    tool_batch::{Answer, Replacement},
    tool_exec::CANCELLED,
};

/// How many text-only answers the explicit-end policy sends back to the
/// model before it accepts an implicit end.
const EXPLICIT_END_RETRIES: u8 = 2;

/// What the model reads after a text-only answer under the explicit-end
/// policy. Fixed: the only thing that decides the next answer is the model.
const END_TURN_NUDGE: &str = "No tool call was made. If the work for this turn is done, call EndTurn with a status. \
     If it is not, make the calls it needs. A turn ends only on a successful EndTurn call.";

/// What the EndTurn call of a mixed answer is told: it never runs.
pub(in crate::agent) const MIXED_END_TURN: &str = "EndTurn must be the only call in the answer. It was not run: make \
     the other calls first, then end the turn with EndTurn alone.";

/// What a text-only answer does under the explicit-end policy
/// ([`Agent::after_text_only`]).
pub(super) enum TextEnd {
    /// Sent back with the nudge: the turn goes on.
    Bounce,
    /// Every nudge spent: the turn ends flagged "ended without EndTurn".
    EndedWithout,
    /// The turn ends as it would without the policy.
    Plain,
}

impl Agent {
    /// Whether the tool source offers `EndTurn` now. A policy with no tool to
    /// end with would bounce every turn for a call the model cannot make; a
    /// running turn judges it on its last request instead
    /// (`Turn::end_offered`), a resume before any request on this.
    pub(in crate::agent) fn end_turn_offered(&self) -> bool {
        self.deps
            .tools()
            .tools()
            .iter()
            .any(|t| t.name() == END_TURN)
    }

    /// Whether the policy holds for the answer just read: on, and the
    /// request it answered offered `EndTurn`.
    pub(super) fn explicit_end(&self, t: &Turn<'_>) -> bool {
        self.explicit_end_turn && t.end_offered
    }

    /// A text-only answer under the explicit-end policy, `answer`, that no
    /// steering kept going: sent back with the fixed nudge while the turn
    /// has retries left ([`TextEnd::Bounce`]), unless the policy is off, the
    /// answer did not end as a plain end (a refusal, a cut), or the turn is
    /// winding down ([`TextEnd::Plain`]). With every retry spent it is
    /// [`TextEnd::EndedWithout`], checked before the step's cut on purpose:
    /// a turn stopped then still carries the flag to the hook. A cut step
    /// with retries left is [`TextEnd::Plain`]: no nudge goes out.
    pub(super) fn after_text_only(
        &mut self,
        answer: &AssistantMessage,
        t: &mut Turn<'_>,
    ) -> TextEnd {
        if !self.explicit_end(t)
            || answer.stop_reason != StopReason::EndTurn
            || t.guard.winding().is_some()
        {
            return TextEnd::Plain;
        }
        if t.explicit_end_retries >= EXPLICIT_END_RETRIES {
            return TextEnd::EndedWithout;
        }
        if t.cut.is_cancelled() {
            return TextEnd::Plain;
        }
        t.explicit_end_retries += 1;
        self.inject_nudge(Some(END_TURN_NUDGE.to_string()), t);
        TextEnd::Bounce
    }

    /// A batch with `EndTurn` beside other calls: they run in order, every
    /// `EndTurn` is answered [`MIXED_END_TURN`] unrun, and the model reads
    /// the results. How the turn ends (a call waits), or None to go on.
    pub(super) async fn reject_mixed_end(
        &mut self,
        calls: &[ToolCall],
        t: &mut Turn<'_>,
    ) -> Option<TurnOutcome> {
        let replacing = Replacement {
            call_ids: (calls.iter())
                .filter(|c| c.name == END_TURN)
                .map(|c| c.id.clone())
                .collect(),
            output: ToolOutput::error(MIXED_END_TURN),
        };
        self.run_tools_replacing(&[], calls, &replacing, t).await;
        if t.waiting {
            return Some(TurnOutcome::new(StopReason::Waiting));
        }
        self.after_tools(t).await;
        None
    }

    /// The sole call of an explicit end. The tool runs, so a bad call is an
    /// ordinary error the model reads, and the turn goes on. Steering queued
    /// by the time it answered takes the place of the host's end hook, as at
    /// an implicit end: the result lands, the steered text after it, and the
    /// turn goes on. Else the host is asked
    /// ([`ask_before_explicit_end`](Self::ask_before_explicit_end)). It never
    /// enters the ordinary post-tool boundary.
    pub(super) async fn at_explicit_end(
        &mut self,
        call: ToolCall,
        t: &mut Turn<'_>,
    ) -> Option<TurnOutcome> {
        let ctx = self.tool_context(t);
        let output = self.run_one(&call, ctx).await;
        let answer = Answer {
            call,
            output,
            duration_ms: 0,
        };
        if answer.output.is_error {
            self.land(answer, t);
            if t.cut.is_cancelled() {
                return Some(TurnOutcome::new(StopReason::Aborted));
            }
            self.after_tools(t).await;
            return None;
        }
        // Taken, its media loaded, before anything lands; then landed with
        // the result, no await between: a resume that finds the result
        // alone takes it as an end the host let through (durable/redo.rs).
        if let Some(steering) = self.take_steering(t).await {
            self.land(answer, t);
            self.land_steering(steering, t);
            return None;
        }
        self.ask_before_explicit_end(answer, t).await
    }

    /// [`before_turn_end`](crate::AgentHooks::before_turn_end) about a sole
    /// `EndTurn` that answered, asked while the assistant answer is still the
    /// last message in history; then the result lands and the turn ends, or
    /// the hook's continuation starts the next step.
    async fn ask_before_explicit_end(
        &mut self,
        answer: Answer,
        t: &mut Turn<'_>,
    ) -> Option<TurnOutcome> {
        let status = answer.call.input.get("status").and_then(|v| v.as_str());
        let outcome = TurnOutcome {
            end_status: status.and_then(|s| s.parse().ok()),
            wound_down: t.guard.winding(),
            ..TurnOutcome::new(StopReason::EndTurn)
        };
        let cancel = t.cut.clone();
        let hooks = self.deps.shared().hooks().clone();
        // The call is open while the host is asked: a compaction it runs
        // must keep it open, not answer it as interrupted.
        let was_held = std::mem::replace(&mut self.holds_open, true);
        let ran = hooks.before_turn_end(self, &outcome, &cancel).await;
        self.holds_open = was_held;
        let spent = self.take_side_spend();
        match settle(ran, &spent, t) {
            // A stop or the cap by the time the host answered: the call is
            // answered CANCELLED (or left to the cap or the resume),
            // although the tool ran (T88).
            Err(end) if end.stop_reason == StopReason::Aborted => {
                self.answer_unrun_unless_left(std::slice::from_ref(&answer.call), CANCELLED, t);
                Some(end)
            }
            // The continuation's media loads before anything lands, then it
            // lands with the result, no await between (durable/redo.rs).
            Ok(Some(text)) => {
                let user = self.user_input(&text, &t.cut).await;
                self.land(answer, t);
                self.land_user(user, None, t);
                None
            }
            // The end, or a hook's error after the tool ran: its real result
            // lands.
            settled => {
                self.land(answer, t);
                Some(settled.err().unwrap_or(outcome))
            }
        }
    }
}
