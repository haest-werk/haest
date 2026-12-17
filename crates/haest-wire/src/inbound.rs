//! [`Inbound`]: what a peer sends, and [`decode`], which checks its version
//! before its shape.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Origin, SideExchange, WIRE_V,
    words::{lenient_opt, word_enum},
};

/// One request from a peer: the wire version, an id the reply echoes, and
/// what it asks ([`Request`], flattened in).
///
/// ```
/// use haest_wire::{Control, Inbound, Request};
///
/// let stop = Inbound::new("r2", Request::Control(Control::Interrupt));
/// let line = serde_json::to_string(&stop)?;
/// assert_eq!(line, r#"{"v":1,"id":"r2","type":"control","verb":"interrupt"}"#);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Inbound {
    /// The wire version the peer speaks; must be [`WIRE_V`].
    pub v: u32,
    /// The request's id: the [`Reply`](crate::Outbound::Reply) echoes it.
    pub id: String,
    /// What it asks.
    #[serde(flatten)]
    pub request: Request,
}

impl Inbound {
    /// A request of this wire version.
    pub fn new(id: impl Into<String>, request: Request) -> Self {
        Self {
            v: WIRE_V,
            id: id.into(),
            request,
        }
    }
}

/// What a peer asks. Tagged by `type` (`snake_case`), fields `camelCase`.
///
/// `turn`, `control`, `approval_answer` and `side_question` need `command`
/// access; the rest only watch. A new request type is additive on the wire, so a `match` has a
/// `_` arm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
#[non_exhaustive]
pub enum Request {
    /// Input for the conversation: a turn of its own when none runs, else it
    /// joins the running turn at its next step. The reply comes when that
    /// turn ends, its result how it ended, as its `turn_end` says it:
    /// `{"stopReason": ..., "error": ...}` (`error` null for none), and
    /// `limit` in `turn_end`'s shape (`{"setting": "max_turn_steps",
    /// "value": 40}`) when a cap stopped it, absent otherwise. A turn cap
    /// ends a turn `max_tokens`, as the model's own output limit does, and a
    /// request too big ends it `error`, as a failed model call does: only
    /// `limit` names the cap. A haest before 0.12 sends no `limit`. A
    /// person's turn no turn read is refused [`UNREAD`](crate::UNREAD)
    /// instead: the person stopped first (see [`Control::Interrupt`]), or a
    /// second try also ended before reading it (a wait whose end could not
    /// be written).
    Turn {
        /// The text.
        text: String,
        /// Whose input it is, for the gate that holds turns nobody asked
        /// for: a host that relays both a person and other agents over one
        /// connection says so per turn. None: the connection's own origin.
        /// It never says more than the connection may: on a connection
        /// whose turns count as an agent's, `human` is read as `agent`.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "lenient_opt"
        )]
        origin: Option<Origin>,
    },
    /// Change or stop the conversation: `verb`, and that verb's own field.
    Control(Control),
    /// The answer to an [`approval_ask`](crate::Outbound::ApprovalAsk).
    ApprovalAnswer {
        /// The ask's number.
        ask: u64,
        /// The answer. One this haest does not know is refused, never
        /// guessed: haest acts on it.
        answer: Answer,
    },
    /// The conversation now: the reply's result is a [`Snapshot`](crate::Snapshot).
    Snapshot,
    /// The messages, and the seq they are current to: the reply's result is
    /// `{"seq": n, "messages": [...], "numbers": [...]}`. Follow from that
    /// seq. `numbers` holds each message's number in the session (a frame's
    /// `msg`, what a `rewind` names), in the same order: `null` for one the
    /// session holds no number of (a compaction's summary, a result made up
    /// for a call a stop left open). A haest before 0.10 sends no
    /// `numbers`. Asked while a turn, a host's job (a slash command a peer
    /// typed runs as one) or an idle tick runs, it is answered once that
    /// ends, which may take minutes, and a turn may wait on an approval the
    /// asking peer is to answer.
    History,
    /// What the conversation has to offer: the reply's result is an
    /// [`Inventory`](crate::Inventory). Asked while a turn, a host's job
    /// or an idle tick runs, it is answered once that ends, as
    /// [`History`](Self::History) is.
    Inventory,
    /// The slash commands and skills the conversation answers, with what
    /// each says of itself: the reply's result is a
    /// [`Commands`](crate::Commands). Asked when a peer needs them (its
    /// command completion, its skill browser), never with every
    /// [`Inventory`](Self::Inventory): a user's skills may say a lot. Asked
    /// while a turn, a host's job or an idle tick runs, it is answered once
    /// that ends, as [`History`](Self::History) is. A haest before this
    /// request refuses it as a frame that is not a request.
    Commands,
    /// Ask the conversation's model `question` beside the conversation: one
    /// model call with the conversation as it stands now as its context,
    /// then `history`, then the question, with no tools. The reply's result
    /// is a [`SideAnswer`](crate::SideAnswer), its `usage` what the call
    /// cost; nothing enters the conversation's history. That cost is the
    /// conversation's spend: in the `usd` of a `status` frame sent before
    /// the reply (with the running turn's end, while one runs). Answered
    /// while a turn runs too, without waiting for it or stopping it. It
    /// spends money, so it needs `command` access. A failure's code:
    /// [`MODEL_ERROR`](crate::MODEL_ERROR), [`NO_ANSWER`](crate::NO_ANSWER),
    /// [`NO_MODEL`](crate::NO_MODEL), [`CLOSED`](crate::CLOSED),
    /// [`OVER_BUDGET`](crate::OVER_BUDGET) when the conversation has spent
    /// its budget, or [`INVALID_REQUEST`](crate::INVALID_REQUEST) for a
    /// question with nothing in it (no model is asked by either).
    SideQuestion {
        /// What is asked.
        question: String,
        /// The earlier exchanges of the same side thread, oldest first;
        /// none for a thread of its own.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        history: Vec<SideExchange>,
    },
    /// The stream frames after `after`, from the ring (a `gap` first if it
    /// lost some), then the reply; with `follow`, every new frame after it.
    Events {
        /// The last seq the peer has; 0 for all.
        #[serde(default)]
        after: u64,
        /// Keep sending new frames.
        #[serde(default)]
        follow: bool,
    },
}

impl Request {
    /// A turn on `text`, of the connection's own origin.
    ///
    /// ```
    /// use haest_wire::Request;
    ///
    /// assert!(matches!(Request::turn("hi"), Request::Turn { origin: None, .. }));
    /// ```
    pub fn turn(text: impl Into<String>) -> Self {
        Request::Turn {
            text: text.into(),
            origin: None,
        }
    }

    /// A side question on `question`, a thread of its own.
    ///
    /// ```
    /// use haest_wire::{Inbound, Request};
    ///
    /// let asked = Inbound::new("q1", Request::side_question("what is it doing?"));
    /// let line = serde_json::to_string(&asked)?;
    /// assert_eq!(line, r#"{"v":1,"id":"q1","type":"side_question","question":"what is it doing?"}"#);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn side_question(question: impl Into<String>) -> Self {
        Request::SideQuestion {
            question: question.into(),
            history: Vec::new(),
        }
    }

    /// Whether it needs `command` access: `turn`, `control`,
    /// `approval_answer` and `side_question` (which spends money) do.
    pub fn needs_command(&self) -> bool {
        matches!(
            self,
            Request::Turn { .. }
                | Request::Control(_)
                | Request::ApprovalAnswer { .. }
                | Request::SideQuestion { .. }
        )
    }
}

/// What a [`Request::Control`] asks: tagged by `verb` (`snake_case`), with
/// the verb's own field beside it. A verb carries only the field it uses, so
/// `set_model` without a model is not a request (a [`DecodeError::Shape`]).
/// More verbs may come: a `match` has a `_` arm.
///
/// ```
/// use haest_wire::{Control, Request, decode};
///
/// let line = r#"{"v":1,"id":"r1","type":"control","verb":"set_model","model":"anthropic:claude-opus-5-5"}"#;
/// let asked = decode(line)?.request;
/// let model = "anthropic:claude-opus-5-5".to_string();
/// assert_eq!(asked, Request::Control(Control::SetModel { model }));
/// # Ok::<(), haest_wire::DecodeError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verb", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Control {
    /// The person's stop: the running turn stops, and no person's input
    /// sent before it starts. Each person's `turn` that no turn read yet
    /// (one that waits for a turn of its own, or that joined the running
    /// turn and was not read) is refused [`UNREAD`](crate::UNREAD), for its
    /// sender to put back; another program's input goes on as before.
    /// Between turns it stops nothing, and still gives back a person's
    /// input that waits.
    Interrupt,
    /// The model from the next turn on: a running turn ends on the model it
    /// started with, and the reply comes once the change is made.
    SetModel {
        /// `provider:model`.
        model: String,
    },
    /// The effort from the next turn on: a running turn ends on the effort
    /// it started with, and the reply comes once the change is made.
    SetEffort {
        /// The effort's word; None (or `default`) = the model's own default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
    },
    /// A fresh session: new id, empty history. Made once the running turn
    /// ends; the reply comes once it is.
    Clear,
    /// Cut the conversation back to message `to` of `session` (a frame's
    /// `msg`, under the last `status`'s `session`): every message after it
    /// is dropped from what the model reads next, in this process and in
    /// every resume of the session. An answer with tool calls keeps the
    /// results right after it. Made once the running turn ends, and a
    /// `turn` sent after it waits for it, so none of it is cut. A
    /// [`Rewound`](crate::Outbound::Rewound) frame with the last number
    /// kept goes out, then the reply. Refused with
    /// [`UNKNOWN_MESSAGE`](crate::UNKNOWN_MESSAGE) when the session holds
    /// no message of that number to stop at,
    /// [`OTHER_SESSION`](crate::OTHER_SESSION) when the conversation is on
    /// another session now, [`TURN_OPEN`](crate::TURN_OPEN) while a
    /// durable turn is not over.
    Rewind {
        /// The session the number is of.
        session: String,
        /// The number of the last message to keep.
        to: u64,
    },
    /// EXPERIMENTAL: send `event` to the conversation, with `payload`: the
    /// turn that waits for it (a durable turn's Wait call) goes on. The reply
    /// comes once the event is recorded, before that turn runs; it is an
    /// error when nothing waits for the event.
    Wake {
        /// The event's name, as the Wait call named it.
        event: String,
        /// What comes with it: any JSON; none is `null`.
        #[serde(default, skip_serializing_if = "Value::is_null")]
        payload: Value,
    },
    /// End the conversation.
    Close,
    /// Where the conversation compacts itself, from the next check on:
    /// `percent` of the window (10-99: lower, the prompt and the tools alone
    /// would pass it); 0 = its settings' mark again. For this process only
    /// (the settings stay the record). The reply comes once the change is
    /// made, after a running turn.
    SetCompactAt {
        /// Percent of the context window.
        percent: u8,
    },
    /// Whether an idle conversation compacts itself before its prompt cache
    /// expires (when the summary costs less than writing it all again), for
    /// this process only. The reply comes once the change is made.
    SetIdleCompact {
        /// On or off; absent: as the settings say again.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<bool>,
    },
    /// Stop the running subagent `name` (its `subagent_started` name), as
    /// its StopAgent tool would: at once, a turn running or not. Refused
    /// when no subagent by that name runs.
    StopAgent {
        /// The subagent's name.
        name: String,
    },
    /// Hand `text` to the running subagent `name`: it reads it at its next
    /// step, a turn running or not. Refused when it cannot be reached
    /// (finished, or never ran here); main reads a person's input as a
    /// `turn`.
    MessageAgent {
        /// The subagent's name.
        name: String,
        /// What is written.
        text: String,
        /// The name the subagent reads it is from; None for haest's own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        /// Whose it is, as a turn's `origin`: never more than the
        /// connection's grant. None: the grant's.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "lenient_opt"
        )]
        origin: Option<Origin>,
    },
    /// Stop the background job `job` (a shell command run in the
    /// background, by its id), as KillShell would: at once. Refused when no
    /// job by that id runs. (`job`, since `id` is the request's.)
    StopJob {
        /// The job's id.
        job: String,
    },
}

word_enum! {
    /// How a peer answers an approval ask. More answers may come (for this
    /// session only, deny always): a `match` has a `_` arm, which denies. A
    /// peer's `approval_answer` with an answer this haest does not know is
    /// refused (haest acts on it, so never guesses); in an
    /// [`approval_answered`](crate::Outbound::ApprovalAnswered) frame it
    /// reads as None, so the ask still ends, and nobody is told it was
    /// denied when it may have been allowed.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum Answer ("answer") {
        /// Allow this call.
        Allow = "allow",
        /// Allow, and every later ask with the same tool and key.
        Always = "always",
        /// Refuse it.
        Deny = "deny",
    }
}

/// Why a peer's line is not a request: the [`Reply`](crate::Outbound::Reply)'s
/// error text.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DecodeError {
    /// It is not JSON.
    #[error("the frame is not JSON")]
    Json(#[source] serde_json::Error),
    /// It is of another wire version: refused before its shape is read.
    #[error("the frame is wire version {got}; this end speaks version {want}")]
    Version {
        /// The frame's `v`.
        got: u64,
        /// [`WIRE_V`].
        want: u32,
    },
    /// It has no numeric `v`, so no version to check.
    #[error("the frame has no numeric v")]
    NoVersion,
    /// It is JSON of this version, but not a request (no `id`, an unknown
    /// `type`, a field missing or of the wrong kind); the parser's reason is
    /// its source.
    #[error("the frame is not a request")]
    Shape(#[source] serde_json::Error),
}

/// One line from a peer as a request: its version checked first, so a peer
/// on another version gets [`DecodeError::Version`], never a pile of shape
/// errors.
///
/// # Errors
///
/// A [`DecodeError`] that says what is wrong with the line.
pub fn decode(line: &str) -> Result<Inbound, DecodeError> {
    decode_value(serde_json::from_str(line).map_err(DecodeError::Json)?)
}

/// [`decode`] for a value already parsed (a WebSocket text message).
///
/// # Errors
///
/// [`DecodeError::NoVersion`], [`DecodeError::Version`] or
/// [`DecodeError::Shape`].
pub fn decode_value(value: Value) -> Result<Inbound, DecodeError> {
    let Some(v) = value.get("v").and_then(Value::as_u64) else {
        return Err(DecodeError::NoVersion);
    };
    if v != u64::from(WIRE_V) {
        return Err(DecodeError::Version {
            got: v,
            want: WIRE_V,
        });
    }
    serde_json::from_value(value).map_err(DecodeError::Shape)
}

#[cfg(test)]
mod tests;
