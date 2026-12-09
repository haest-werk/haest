//! How a turn ended: [`TurnOutcome`], and the [`LoopEvent::TurnEnd`] event
//! made from it and read back.

use super::LoopEvent;
use crate::{
    messages::{ErrorKind, StopReason, Usage},
    remedy::Limit,
    threshold::Meter,
};

/// The name of the tool a model ends its turn with under the explicit-end
/// policy. The loop and the tool share this one spelling.
pub const END_TURN: &str = "EndTurn";

crate::word_enum! {
    /// The model's declared status when it successfully calls `EndTurn`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum EndTurnStatus ("EndTurn status") {
        /// The work for this turn is complete.
        Complete = "complete",
        /// The model cannot proceed because of a blocker.
        Blocked = "blocked",
        /// The model needs input before it can proceed.
        NeedsInput = "needs_input",
    }
}

impl LoopEvent {
    /// The [`TurnEnd`](Self::TurnEnd) event of a turn that ended as `end`,
    /// having spent `usage` in `duration_ms`. The event does not carry
    /// [`TurnOutcome::input_unread`]: that is for the caller who handed the
    /// input in, not for whoever watches the stream.
    ///
    /// ```
    /// use haest_core::{LoopEvent, StopReason, TurnOutcome, Usage};
    ///
    /// let end = TurnOutcome::new(StopReason::EndTurn);
    /// let ev = LoopEvent::turn_end(end.clone(), Usage::default(), 12);
    /// assert_eq!(ev.to_turn_outcome(), Some(end));
    /// ```
    pub fn turn_end(end: TurnOutcome, usage: Usage, duration_ms: u64) -> Self {
        let TurnOutcome {
            stop_reason,
            error,
            limit,
            error_kind,
            wound_down,
            end_status,
            ended_without_end_turn,
            input_unread: _,
        } = end;
        Self::TurnEnd {
            stop_reason,
            usage,
            duration_ms,
            error,
            limit,
            error_kind,
            wound_down,
            end_status,
            ended_without_end_turn,
        }
    }

    /// How the turn ended, for a [`TurnEnd`](Self::TurnEnd); None for any
    /// other event.
    #[must_use]
    pub fn to_turn_outcome(&self) -> Option<TurnOutcome> {
        let Self::TurnEnd {
            stop_reason,
            error,
            limit,
            error_kind,
            wound_down,
            end_status,
            ended_without_end_turn,
            ..
        } = self
        else {
            return None;
        };
        Some(TurnOutcome {
            stop_reason: *stop_reason,
            error: error.clone(),
            limit: *limit,
            error_kind: *error_kind,
            wound_down: *wound_down,
            end_status: *end_status,
            ended_without_end_turn: *ended_without_end_turn,
            input_unread: false,
        })
    }
}

/// How a turn ended: the [`LoopEvent::TurnEnd`] event without its tallies.
/// [`Agent::run`](crate::Agent::run) returns it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[must_use = "a turn can end in an error"]
pub struct TurnOutcome {
    /// Why it ended. [`StopReason::MaxTokens`] here means the model's own
    /// output limit cut its last answer (`limit` None), or a turn cap or the
    /// conversation budget stopped the turn (`limit` says which).
    pub stop_reason: StopReason,
    /// What went wrong, or which cap was hit; None for a turn that ended
    /// normally. For [`StopReason::Error`] it is the cause alone: what
    /// failed, or why the host stopped the turn (an `Err` from
    /// [`before_model_call`](crate::AgentHooks::before_model_call), a mod's
    /// stop, a threshold that stops on a reading with no `limit`). For any
    /// stop but `Error`, a sentence that says the turn stopped and why (`Turn
    /// stopped: ...`), shown as it is. An interrupted turn
    /// ([`StopReason::Aborted`]) needs none, and a front end shows none.
    pub error: Option<String>,
    /// The cap that stopped it, when one did: a turn cap, the conversation's
    /// budget, a request too big to send, a threshold that stops when its
    /// reading has one ([`Action::Stop`](crate::threshold::Action::Stop)). A host
    /// matches it (`Some(Limit::Conversation(_))`) instead of reading `error`.
    pub limit: Option<Limit>,
    /// What sort of failure ended it, when a failed model call did: the
    /// call's [`AssistantMessage::error_kind`](crate::AssistantMessage::error_kind).
    pub error_kind: Option<ErrorKind>,
    /// The meter the turn was told to wind down on
    /// ([`wind_down`](crate::wind_down)), when it was: the model was asked
    /// to conclude with what it had. A turn that then answered ends
    /// [`StopReason::EndTurn`] with no `error` and no `limit` (no cap
    /// stopped it), and its work may be unfinished: haest-tools hands such
    /// a subagent's answer to its parent as stopped early.
    pub wound_down: Option<Meter>,
    /// The model's status from its successful `EndTurn` call, if any.
    pub end_status: Option<EndTurnStatus>,
    /// The explicit-end policy exhausted its retries and accepted an implicit end.
    pub ended_without_end_turn: bool,
    /// The turn ended before it read the input it was given, which is the
    /// caller's again: nothing keeps it. A fresh turn that began in a busy
    /// period the person had stopped ([`AgentControl::busy`](crate::AgentControl::busy))
    /// ends so, [`StopReason::Aborted`] and nothing in history; so does a
    /// host's turn that goes on with an earlier one first (a durable
    /// resume) and ends there, with that one's ending. A stored durable run
    /// that begins stopped goes on and ends with no input of its own: false
    /// for it.
    pub input_unread: bool,
}

impl TurnOutcome {
    /// An ending with no error text.
    pub fn new(stop_reason: StopReason) -> Self {
        Self {
            stop_reason,
            error: None,
            limit: None,
            error_kind: None,
            wound_down: None,
            end_status: None,
            ended_without_end_turn: false,
            input_unread: false,
        }
    }
    /// An ending that says why.
    pub fn error(stop_reason: StopReason, error: impl Into<String>) -> Self {
        Self {
            error: Some(error.into()),
            ..Self::new(stop_reason)
        }
    }
    /// The same ending, stopped by `limit`.
    pub fn with_limit(mut self, limit: Limit) -> Self {
        self.limit = Some(limit);
        self
    }

    /// One line a front end shows when the turn needs the person's
    /// attention: the model said it was blocked or needs input, or it
    /// ended without an `EndTurn` after the explicit-end policy exhausted
    /// its retries. None for a plain finish and for a declared complete.
    #[must_use]
    pub fn end_note(&self) -> Option<&'static str> {
        Self::end_note_for(self.end_status, self.ended_without_end_turn)
    }

    /// The end note of a turn-end frame's two fields, for front ends that
    /// already hold the event rather than a [`TurnOutcome`].
    #[must_use]
    pub fn end_note_for(
        end_status: Option<EndTurnStatus>,
        ended_without_end_turn: bool,
    ) -> Option<&'static str> {
        match end_status {
            Some(EndTurnStatus::Blocked) => Some("Turn blocked: the agent cannot proceed."),
            Some(EndTurnStatus::NeedsInput) => {
                Some("Turn needs input: the agent is waiting on you.")
            }
            // The declared status wins over the implicit-end flag: a
            // complete call is the cleanest end there is.
            Some(EndTurnStatus::Complete) => None,
            None => ended_without_end_turn.then_some("Turn ended without a complete EndTurn call."),
        }
    }
}
