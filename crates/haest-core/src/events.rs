//! What one turn of the loop emits, in order: [`LoopEvent`], delivered to an
//! [`EventSink`] the host passes to [`Agent::run`](crate::Agent::run).
//!
//! A host renders them, a CLI prints them, `--json` writes each as one NDJSON
//! line (the serde shape is stable, and a Rust program reads such a line back
//! with `serde_json::from_str::<LoopEvent>`). A word a newer haest adds never
//! loses the event: a stop reason this one does not know reads as `error`, a
//! `turn_end`'s limit set by a setting it does not know as none (and a meter
//! it wound down on, likewise), and a media part or an answer's part of a
//! kind it does not know is left out. One turn emits:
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
    threshold::Meter,
    tool::{JsonMap, ToolOutput},
};

mod outcome;

pub use outcome::{END_TURN, EndTurnStatus, TurnOutcome};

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
    /// How a host shows one tool call: the kind and canonical input its
    /// tool states ([`Tool::kind`](crate::Tool::kind), [`Tool::canonical_input`](crate::Tool::canonical_input)).
    /// Told once per call of an answer, right before that [`LoopEvent::Assistant`],
    /// when the call's whole input is known. A call of no tool is shown as
    /// `agent.unknown` with its input as given.
    ToolCallShown {
        /// The call's id ([`ToolCall::id`]).
        id: String,
        /// The tool's kind, in the host's vocabulary.
        kind: String,
        /// The input in the shape a host renders from.
        canonical: JsonMap,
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
    /// Made with [`LoopEvent::turn_end`]; [`LoopEvent::to_turn_outcome`]
    /// reads its ending back.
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
        /// Why the turn stopped, for an error or a cap
        /// ([`TurnOutcome::error`]): for [`StopReason::Error`] the cause
        /// alone, what failed or why the host stopped the turn; for any stop
        /// but `Error`, a sentence that says the turn stopped and why (`Turn
        /// stopped: ...`), shown as it is.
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
        /// The meter the turn wound down on, when it was told to
        /// ([`TurnOutcome::wound_down`]): `"woundDown": "turn_usd"`.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            serialize_with = "crate::threshold::meter_word",
            deserialize_with = "crate::threshold::meter_from_word"
        )]
        wound_down: Option<Meter>,
        /// The status declared by a successful `EndTurn` call.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "crate::words::optional_known_word"
        )]
        end_status: Option<EndTurnStatus>,
        /// True when the explicit-end policy exhausted its retries.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        ended_without_end_turn: bool,
    },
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
