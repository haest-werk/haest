//! How a turn ends on its own: on a reply with no tool call, which is the
//! answer (T92, PLAN D99). Nothing is sent back, but for what may keep the
//! turn going first, in this order: steering queued by then lands; a
//! finished reply the human cannot see gets one re-prompt (T92 D3); and a
//! reply at a real end may get the turn's one continuation (the quiet
//! nudge, PLAN D101). Then the host's end hook decides.
//!
//! A real end is a reply with no tool call that nothing else keeps going:
//! no steering waits (the caller landed none), the person did not stop the
//! turn and it is not out of time, it is not winding down, it does not
//! come right after a call that asked the human
//! ([`Tool::interactive`](crate::Tool::interactive): the model asked and
//! waits for the answer as the person's next input), and nothing the agent
//! started can wake it later
//! ([`AgentHooks::can_wake`](crate::AgentHooks::can_wake), asked of the
//! agent's own hooks). A subagent's end is one too (T142): its reply goes
//! back to its parent as its answer, and nobody is there to tell it to go
//! on. Today the one continuation is the quiet nudge (T135); the open-task
//! reminder (T79) is meant to be sent from the same place, under the same
//! conditions.
//!
//! The quiet nudge: a model the facts opt in
//! ([`ModelFacts::nudge_text_end`](crate::catalog::ModelFacts::nudge_text_end))
//! that ends a turn on visible text is asked, once a turn, to take a step
//! it only described or to reply with nothing. Meta's Muse models end
//! turns on a progress note ("Now I'll run the tests.") and never mark an
//! answer final, so the turn cannot tell the two apart from the reply.
//!
//! The reply to the nudge is kept off screen by its shape, never its words:
//! its call's text and thinking deltas are held until it streams a tool
//! call (then they are shown, and the step goes on as any other), and a
//! reply that ends with no call and did not fail is never shown at all (no
//! deltas, no [`LoopEvent::Assistant`]). It
//! stays in history for the model, marked
//! ([`AssistantMessage::hidden`]); the human already has the reply the
//! nudge followed. The nudge's notice is held with its reply (T142, PLAN
//! D102): told right before the reply's deltas once it calls a tool, so the
//! human sees why work started again, and never told for a reply kept off
//! screen. (The empty-reply re-prompt's notice is told as it is sent.) The
//! nudge is marked as the loop's own
//! ([`UserMessage::nudge`]), so a
//! reader of the answer that ended the turn goes past both
//! ([`last_answer`](crate::messages::last_answer)), and a history drawn
//! again draws it as the turn went by ([`went_by`](crate::messages::went_by)).

use super::Turn;
use crate::{
    agent::Agent,
    events::{LoopEvent, TurnOutcome},
    messages::{AssistantMessage, AssistantPart, Message, Nudge, StopReason, UserMessage},
    run::finished,
};

/// Claude Code's one re-prompt after a reply with no visible text: the
/// human saw nothing, so the turn is asked once more for a visible answer.
pub(in crate::agent) const EMPTY_REPROMPT: &str = "[Your previous response had no visible output. Please continue and produce a user-visible response.]";

/// The quiet nudge, word for word (measured on Muse Ember in T135: 6 of 6
/// held the ask, done answers ended, no stops left).
pub(in crate::agent) const QUIET_NUDGE: &str = "Your last message made no tool call, so the turn ends here unless you act. If you described a step you have not taken, take it now with a tool call. If you asked the user something, are waiting on them, or are finished, reply with an empty message: they already have your last message.";

/// Where a turn is with its one quiet nudge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::agent) enum QuietNudge {
    /// Not sent this turn.
    #[default]
    Unsent,
    /// Sent: the next model call is its reply.
    Sent,
    /// Its reply landed: the next answer the loop reads is that reply,
    /// unless a model call goes out first (a resume that ran the reply's
    /// tools), which finds it read.
    Replied,
    /// Sent and answered: not again this turn.
    Spent,
}

impl QuietNudge {
    /// A model call goes out: whether it is the reply to the nudge.
    pub(super) fn call(&mut self) -> bool {
        match *self {
            Self::Sent => {
                *self = Self::Replied;
                true
            }
            Self::Replied => {
                *self = Self::Spent;
                false
            }
            Self::Unsent | Self::Spent => false,
        }
    }

    /// The loop reads an answer: whether it is the reply to the nudge.
    pub(super) fn answer(&mut self) -> bool {
        let replied = *self == Self::Replied;
        if replied {
            *self = Self::Spent;
        }
        replied
    }

    /// Where a resumed durable run was, from its own messages (never the
    /// history before it: an earlier turn's nudge is that turn's): no quiet
    /// nudge ([`Nudge::Quiet`]) is Unsent; a nudge with no finished answer
    /// after it is Sent; with one, that answer is its reply (Replied); with
    /// more, Spent. An answer that failed or was stopped is not counted: the
    /// resume asks the model again past it ([`past_cut_answers`]), and that
    /// call is the reply.
    ///
    /// [`past_cut_answers`]: crate::agent::durable::cut::past_cut_answers
    pub(in crate::agent) fn resumed(run: &[Message]) -> Self {
        let Some(at) = run.iter().rposition(|m| is_nudge(m, Nudge::Quiet)) else {
            return Self::Unsent;
        };
        let answers = run[at + 1..]
            .iter()
            .filter(|m| matches!(m, Message::Assistant(a) if finished(a.stop_reason)));
        match answers.count() {
            0 => Self::Sent,
            1 => Self::Replied,
            _ => Self::Spent,
        }
    }
}

/// Whether a resumed durable run's own messages (`run`) hold its turn's
/// empty-reply re-prompt ([`Nudge::EmptyReprompt`]): spent, not sent again.
pub(in crate::agent) fn reprompted(run: &[Message]) -> bool {
    run.iter().any(|m| is_nudge(m, Nudge::EmptyReprompt))
}

/// Whether `m` is the loop's own `kind` of nudge, by its mark
/// ([`UserMessage::nudge`]).
fn is_nudge(m: &Message, kind: Nudge) -> bool {
    nudge_of(m, kind).is_some()
}

/// `m` when it is the loop's own `kind` of nudge ([`is_nudge`]).
fn nudge_of(m: &Message, kind: Nudge) -> Option<&UserMessage> {
    match m {
        Message::User(u) if u.nudge == Some(kind) => Some(u),
        _ => None,
    }
}

/// The quiet nudge's notice, as its reply's call holds it
/// ([`LoopEvent::Guard`]): the last quiet nudge in
/// `history`, as it was written (a durable resume's included).
pub(super) fn quiet_notice(history: &[Message]) -> Vec<LoopEvent> {
    let nudge = history.iter().rev().find_map(|m| nudge_of(m, Nudge::Quiet));
    let notice = nudge.map(|u| LoopEvent::Guard {
        text: u.content.clone(),
    });
    notice.into_iter().collect()
}

/// Whether the reply to the nudge stays off screen: it called no tool and
/// did not fail (a failed call's error is the human's to see).
pub(super) fn stays_quiet(reply: &AssistantMessage) -> bool {
    reply.stop_reason != StopReason::Error && reply.tool_calls().next().is_none()
}

/// Whether a reply shows the human anything: a text part with more than
/// white space in it. Thinking is not the human's to read. (Not
/// `tool_changes::says_something`: that counts signed thinking, for the
/// tool-change placement gate.)
fn has_visible_text(answer: &AssistantMessage) -> bool {
    answer
        .content
        .iter()
        .any(|p| matches!(p, AssistantPart::Text { text, .. } if !text.trim().is_empty()))
}

impl Agent {
    /// `answer`, with no tool call, would end the turn (the module doc's
    /// order); `nudge_reply` says it is the reply to the quiet nudge. How
    /// the turn ends, or None to go on.
    pub(super) async fn without_calls(
        &mut self,
        answer: &AssistantMessage,
        nudge_reply: bool,
        t: &mut Turn<'_>,
    ) -> Option<TurnOutcome> {
        // Steered input keeps the turn going: the model has something new
        // to answer.
        if self.inject_queued(t).await {
            return None;
        }
        // The reply to the quiet nudge ends the turn as it is: empty is
        // what the nudge asked for, and it was never shown.
        if !nudge_reply {
            // A finished reply the human cannot see gets one re-prompt.
            if !t.empty_reprompted && ends_on_its_own(answer, t) && !has_visible_text(answer) {
                t.empty_reprompted = true;
                let text = Some(EMPTY_REPROMPT.to_string());
                self.inject_nudge(text, Nudge::EmptyReprompt, t);
                return None;
            }
            if self.continue_at_real_end(answer, t) {
                return None;
            }
        }
        self.at_turn_end(TurnOutcome::new(answer.stop_reason), t)
            .await
    }

    /// `answer`, a reply with no tool call that landed no steering, at a
    /// real end ([`real_end`](Self::real_end)) gets the turn's one
    /// continuation: true when it was sent and the turn goes on, false to
    /// let the turn end.
    fn continue_at_real_end(&mut self, answer: &AssistantMessage, t: &mut Turn<'_>) -> bool {
        // The model's opt-in first: a model not opted in never asks the
        // host whether it can be woken.
        let nudge = t.quiet_nudge == QuietNudge::Unsent
            && (self.deps.shared().facts()).nudge_text_end(&self.model_spec)
            && has_visible_text(answer)
            && self.real_end(answer, t);
        if nudge {
            t.quiet_nudge = QuietNudge::Sent;
            self.inject_nudge(Some(QUIET_NUDGE.to_string()), Nudge::Quiet, t);
        }
        nudge
    }

    /// Whether `answer`, with no tool call and no steering landed, ends the
    /// turn for real (the module doc's conditions).
    fn real_end(&self, answer: &AssistantMessage, t: &Turn<'_>) -> bool {
        ends_on_its_own(answer, t)
            && !self.asked_the_human()
            && !self.deps.shared().hooks().can_wake()
    }

    /// Whether the reply that just landed came right after a batch with an
    /// interactive call in it ([`Tool::interactive`](crate::Tool::interactive)):
    /// the answer before it, with only its tool results (and the loop's own
    /// notices) between them. The last batch only: a model that opened a
    /// dialog, worked on, and then stopped on a progress note is nudged.
    fn asked_the_human(&self) -> bool {
        // The reply itself is the history's last message.
        let mut before = self.history.iter().rev().skip(1);
        let Some(batch) = before.find_map(|m| match m {
            Message::Assistant(a) => Some(Some(a)),
            Message::User(u) if u.nudge.is_none() => Some(None),
            _ => None,
        }) else {
            return false;
        };
        let callable = self.deps.tools().callable();
        batch
            .into_iter()
            .flat_map(AssistantMessage::tool_calls)
            .any(|c| callable.get(&c.name).is_some_and(|tool| tool.interactive()))
    }
}

/// Whether `answer` finished the turn on its own: it ended its call (not
/// cut at its token limit, not refused: those did not finish, and asking
/// again would not change why), the person did not stop the turn and it
/// is not out of time, and it is not winding down (it concludes as it is).
fn ends_on_its_own(answer: &AssistantMessage, t: &Turn<'_>) -> bool {
    answer.stop_reason == StopReason::EndTurn
        && t.guard.winding().is_none()
        && !t.cut.is_cancelled()
}
