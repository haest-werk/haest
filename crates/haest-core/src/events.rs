//! What one turn of the loop emits, in order: [`LoopEvent`], delivered to an
//! [`EventSink`] the host passes to [`Agent::run`](crate::Agent::run).
//!
//! A host renders them, a CLI prints them, `--json` writes each as one NDJSON
//! line (the serde shape is stable, and a Rust program reads such a line back
//! with `serde_json::from_str::<LoopEvent>`). A word a newer haest adds never
//! loses the event: a stop reason this one does not know reads as `error`, a
//! `turn_end`'s limit set by a setting it does not know as none, and a media
//! part or an answer's part of a kind it does not know is left out. One turn
//! emits:
//!
//! 1. [`LoopEvent::User`] for the turn's input;
//! 2. per model call: [`LoopEvent::ModelStart`], the stream's
//!    [`TextDelta`](LoopEvent::TextDelta) / [`ThinkingDelta`](LoopEvent::ThinkingDelta) /
//!    [`ToolCallStart`](LoopEvent::ToolCallStart) events, then
//!    [`LoopEvent::Assistant`] with the whole answer;
//! 3. one [`LoopEvent::ToolResult`] per tool call, in call order (an aborted
//!    turn still answers every call); then the turn's thresholds: a
//!    [`LoopEvent::Guard`] if the model was reminded (the guard's nudge),
//!    another for the wind-down notice (a warning to the human goes to
//!    [`AgentHooks::on_warning`](crate::AgentHooks::on_warning)); and a
//!    [`LoopEvent::User`] if steering input was queued. Back to 2 while the
//!    model calls tools or steering arrived;
//! 4. [`LoopEvent::TurnEnd`], always last, exactly once.
//!
//! A model call that never went out (no provider for the spec, a request
//! over [`max_request_tokens`](crate::caps::TurnCaps::max_request_tokens))
//! is an [`Assistant`](LoopEvent::Assistant) event with no `ModelStart`
//! before it. A
//! turn refused because another one is running emits only `TurnEnd`.
//!
//! ```
//! use haest_core::{EventSink, LoopEvent};
//!
//! // A closure is a sink; so is a `Vec<LoopEvent>` and a tokio unbounded sender.
//! let mut events = Vec::new();
//! let mut sink = |ev: LoopEvent| events.push(ev);
//! sink.emit(LoopEvent::TextDelta { text: "hi".into() });
//! // Each event is one JSON line in `--json` output.
//! assert_eq!(serde_json::to_string(&events[0])?, r#"{"type":"text_delta","text":"hi"}"#);
//! # Ok::<(), serde_json::Error>(())
//! ```

use serde::{Deserialize, Serialize};

use crate::{
    messages::{
        AssistantMessage, ErrorKind, StopReason, ToolCall, ToolResultMessage, Usage, UserMessage,
    },
    remedy::Limit,
    tool::ToolOutput,
};

/// One thing that happened in a turn. Serialized with a snake_case `type` tag
/// and camelCase fields (`{"type":"turn_end","stopReason":"end_turn",...}`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
#[non_exhaustive]
pub enum LoopEvent {
    /// A user message entered history (the turn's input, or queued steering).
    User {
        /// The message as history keeps it, attached media included.
        message: UserMessage,
    },
    /// A model call is about to go out.
    ModelStart {
        /// The id of the provider serving it.
        provider: String,
        /// The provider's model id.
        model: String,
    },
    /// A piece of answer text, as the model streams it.
    TextDelta {
        /// The new text.
        text: String,
    },
    /// A piece of the model's reasoning, as it streams.
    ThinkingDelta {
        /// The new reasoning text.
        text: String,
    },
    /// A tool call began in the model's stream: the text before it was narration.
    ToolCallStart {
        /// The call's id, the one its answer and its result carry: the
        /// provider's, or the one the loop renamed a repeated id to
        /// ([`ToolCall::id`]).
        id: String,
        /// The tool's name.
        name: String,
    },
    /// The model's complete answer (also a refused call that never went out).
    Assistant {
        /// The answer, as history keeps it. A refused call's answer is NOT
        /// in history: nothing was sent.
        message: AssistantMessage,
    },
    /// A tool call was answered; its result is in history.
    ToolResult {
        /// The call it answers.
        call: ToolCall,
        /// The result as history keeps it and the model reads it.
        message: ToolResultMessage,
        /// The tool's whole output, including what only the host sees
        /// (`result`, `title`, costs).
        output: ToolOutput,
        /// From the start of the call's batch to its answer.
        duration_ms: u64,
    },
    /// The turn guard nudged the model (the text it was sent); the human must see it too.
    Guard {
        /// The nudge, as the model received it.
        text: String,
    },
    /// The turn is over. Always the last event of a turn, exactly once.
    /// Made with [`LoopEvent::turn_end`]; [`LoopEvent::turn_outcome`] reads
    /// its ending back.
    #[non_exhaustive]
    TurnEnd {
        /// How the turn ended.
        #[serde(deserialize_with = "crate::words::lenient")]
        stop_reason: StopReason,
        /// What the whole turn cost: every model call, a summary a hook paid
        /// for, and every tool's own spend.
        usage: Usage,
        /// Wall-clock time of the turn.
        duration_ms: u64,
        /// Why the turn stopped, for an error or a cap.
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        /// The cap that stopped it, when one did ([`TurnOutcome::limit`]):
        /// the setting that sets it and its value,
        /// `{"setting": "max_turn_steps", "value": 40}`.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "crate::remedy::limit_or_none"
        )]
        limit: Option<Limit>,
        /// What sort of failure ended it, when a failed model call did
        /// ([`TurnOutcome::error_kind`]): `"errorKind": "rate_limited"`.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "crate::words::lenient_opt"
        )]
        error_kind: Option<ErrorKind>,
    },
}

impl LoopEvent {
    /// The [`TurnEnd`](Self::TurnEnd) event of a turn that ended as `end`,
    /// having spent `usage` in `duration_ms`.
    ///
    /// ```
    /// use haest_core::{LoopEvent, StopReason, TurnOutcome, Usage};
    ///
    /// let end = TurnOutcome::new(StopReason::EndTurn);
    /// let ev = LoopEvent::turn_end(&end, Usage::default(), 12);
    /// assert_eq!(ev.turn_outcome(), Some(end));
    /// ```
    pub fn turn_end(end: &TurnOutcome, usage: Usage, duration_ms: u64) -> Self {
        Self::TurnEnd {
            stop_reason: end.stop_reason,
            usage,
            duration_ms,
            error: end.error.clone(),
            limit: end.limit,
            error_kind: end.error_kind,
        }
    }

    /// How the turn ended, for a [`TurnEnd`](Self::TurnEnd); None for any
    /// other event.
    #[must_use]
    pub fn turn_outcome(&self) -> Option<TurnOutcome> {
        let Self::TurnEnd {
            stop_reason,
            error,
            limit,
            error_kind,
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
    /// What went wrong, or which cap was hit; None for a turn that ended normally.
    pub error: Option<String>,
    /// The cap that stopped it, when one did: a turn cap, the conversation's
    /// budget, a request too big to send, a threshold that stops. A host
    /// matches it (`Some(Limit::Conversation(_))`) instead of reading `error`.
    ///
    /// On a turn that ended [`StopReason::EndTurn`] it is the cap the turn
    /// WOUND DOWN on ([`wind_down`](crate::wind_down)): the model was told
    /// to conclude with what it had, and did, so `error` is None but the
    /// work may be unfinished.
    pub limit: Option<Limit>,
    /// What sort of failure ended it, when a failed model call did: the
    /// call's [`AssistantMessage::error_kind`](crate::AssistantMessage::error_kind).
    pub error_kind: Option<ErrorKind>,
}

impl TurnOutcome {
    /// An ending with no error text.
    pub fn new(stop_reason: StopReason) -> Self {
        Self {
            stop_reason,
            error: None,
            limit: None,
            error_kind: None,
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
    /// The same ending, a failure of sort `kind`.
    pub fn with_error_kind(mut self, kind: ErrorKind) -> Self {
        self.error_kind = Some(kind);
        self
    }
}

/// Where a turn's events go.
///
/// Implemented for any `FnMut(LoopEvent) + Send` closure, for `Vec<LoopEvent>`
/// (collects them) and for a tokio `UnboundedSender<LoopEvent>` (a closed
/// channel drops the event). [`emit`](EventSink::emit) is called inline on
/// the loop's task: a slow sink slows the turn.
pub trait EventSink: Send {
    /// Take one event. Events arrive in the order described in the
    /// [module docs](self).
    fn emit(&mut self, ev: LoopEvent);

    /// Take one event whose message entered history as message `number`
    /// of the session (its place among the session file's messages,
    /// [`rewind_point`](crate::session::rewind_point)). A host that keeps a
    /// session file numbers them (haest-runtime does); the loop alone
    /// calls [`emit`](Self::emit). Default: `emit`, the number dropped,
    /// for a sink at the end of the line that has no use for it (a closure,
    /// a `Vec`). A sink that hands events on to another must forward this
    /// one too, or the number is lost on the way: haest's own wrappers
    /// implement every method (`#[warn(clippy::missing_trait_methods)]`).
    fn emit_numbered(&mut self, ev: LoopEvent, number: u64) {
        let _ = number;
        self.emit(ev);
    }
}

impl<F: FnMut(LoopEvent) + Send> EventSink for F {
    fn emit(&mut self, ev: LoopEvent) {
        self(ev)
    }
}

impl EventSink for tokio::sync::mpsc::UnboundedSender<LoopEvent> {
    fn emit(&mut self, ev: LoopEvent) {
        let _ = self.send(ev);
    }
}

/// Collects every event, for tests.
impl EventSink for Vec<LoopEvent> {
    fn emit(&mut self, ev: LoopEvent) {
        self.push(ev)
    }
}

/// Any sink, the caller's own type or a `dyn EventSink`, as one the loop
/// holds as `&mut dyn EventSink`: an unsized one cannot be coerced to it
/// directly, this sized wrapper can.
pub(crate) struct Forward<'a, S: ?Sized>(pub(crate) &'a mut S);

#[warn(clippy::missing_trait_methods)]
impl<S: EventSink + ?Sized> EventSink for Forward<'_, S> {
    fn emit(&mut self, ev: LoopEvent) {
        self.0.emit(ev)
    }

    fn emit_numbered(&mut self, ev: LoopEvent, number: u64) {
        self.0.emit_numbered(ev, number)
    }
}

#[cfg(test)]
mod tests;
