//! The conversation as data: [`Message`] and everything inside it.
//!
//! This is what the loop keeps in memory ([`Agent::history`]), what the
//! session JSONL stores, and what each [`Provider`] converts to its own wire
//! format. Nothing here knows about a model vendor or a host.
//!
//! A history the loop wrote has one shape every provider accepts: a
//! [`Message::User`] opens it, each [`Message::Assistant`] that called tools is
//! followed by one [`Message::Tool`] per [`ToolCall`], in call order, and any
//! further user input (steering, the turn guard's nudge) comes after those
//! results. A [`Message::ToolChange`] sits right after a user or tool
//! message and right before an answer.
//!
//! The serde shape (camelCase keys, `role` / `type` tags) stays the same across
//! haest versions, so a session file an older haest wrote replays in a newer one.
//!
//! ```
//! use haest_core::{AssistantMessage, AssistantPart, Message};
//!
//! let mut answer = AssistantMessage::start("anthropic", "claude-x");
//! answer.content.push(AssistantPart::text("hi"));
//! let history = vec![Message::user("say hi"), Message::Assistant(answer)];
//!
//! let line = serde_json::to_string(&history[0])?;
//! assert_eq!(line, r#"{"role":"user","content":"say hi"}"#);
//! # Ok::<(), serde_json::Error>(())
//! ```
//!
//! [`Agent::history`]: crate::Agent::history
//! [`Provider`]: crate::Provider

mod from_loop;
mod known;
mod part;
mod tool_change;
pub(crate) mod usage;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) use from_loop::last_shown_text;
pub use from_loop::{Nudge, last_answer, went_by};
use known::known_types;
pub(crate) use known::{has_variant, known_media};
pub use part::{AssistantPart, TextPhase, ToolCall};
pub use tool_change::{ToolChange, ToolChangeMessage};
pub use usage::Usage;
pub(crate) use usage::{add_cost, dollars, is_false, real_cost};

crate::word_enum! {
    /// Why a model call ended ([`AssistantMessage::stop_reason`]), or a whole
    /// turn ([`TurnOutcome::stop_reason`](crate::TurnOutcome::stop_reason)).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum StopReason ("stop reason") {
        /// The model finished its answer.
        EndTurn = "end_turn",
        /// The model stopped so the tools it called could run.
        ToolUse = "tool_use",
        /// The answer hit its output token limit. For a turn: the model's own
        /// output limit cut its last answer (the turn's `limit` and `error`
        /// are None), or a turn cap or the conversation budget stopped it
        /// (`limit` says which, `error` says it in words).
        MaxTokens = "max_tokens",
        /// The model or the provider's filter declined to answer.
        Refusal = "refusal",
        /// Cancelled: [`AgentControl::abort`](crate::AgentControl::abort), or the
        /// request's cancel token.
        Aborted = "aborted",
        /// The call failed, or never went out; the message's `error_message` (or
        /// the turn's `error`) says why.
        Error = "error",
        /// A turn only: a durable run ([`crate::run`]) waits. A tool answered
        /// that the turn waits ([`ToolOutput::waits`](crate::ToolOutput::waits)):
        /// its call has no result yet, and the run goes on when the host
        /// resumes it.
        Waiting = "waiting",
    }
}

/// A stop reason a newer haest added, in a session file or an event, reads as
/// [`StopReason::Error`], the reading that claims least: no clean finish, no
/// cut ([`Aborted`](StopReason::Aborted)), no wait on a tool
/// ([`Waiting`](StopReason::Waiting)). Like any failed call it leaves a
/// durable run resumable: a run whose last answer reads so, and that has no
/// `run_end`, resumes by asking the model again.
impl crate::words::Unknown for StopReason {
    const UNKNOWN: Self = StopReason::Error;
}

crate::word_enum! {
    /// What sort of failure a model call had ([`AssistantMessage::error_kind`]),
    /// as a program branches on it where `error_message` is for a person. A
    /// provider sets it from what the API said (its own error type, else the
    /// status); a failure it cannot name leaves it None.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum ErrorKind ("error kind") {
        /// The account, or the key, has no credit left (402, `insufficient_quota`).
        /// Retrying does not help; the human adds credit or raises the key's limit.
        PaymentRequired = "payment_required",
        /// A rate limit (429): wait and retry.
        RateLimited = "rate_limited",
        /// The provider is overloaded or down (503, 529): wait and retry.
        Overloaded = "overloaded",
        /// The request does not fit the model's context window.
        ContextLength = "context_length",
        /// The key is missing, wrong or revoked (401).
        Unauthorized = "unauthorized",
        /// The key may not do this (403).
        Forbidden = "forbidden",
        /// A content filter or the model's policy declined it.
        ContentPolicy = "content_policy",
        /// The provider did not answer in time (408, 504).
        Timeout = "timeout",
        /// The request is malformed (400): sent again unchanged, it fails again.
        InvalidRequest = "invalid_request",
        /// A kind this haest does not know: one a newer haest wrote.
        Other = "other",
    }
}

/// A kind a newer haest added, in a session file or an event, reads as
/// [`ErrorKind::Other`].
impl crate::words::Unknown for ErrorKind {
    const UNKNOWN: Self = ErrorKind::Other;
}

crate::word_enum! {
    /// What sort of media a [`MediaPart`] is. The words are OpenRouter's
    /// modality names (`file` = a PDF), one for one with a catalog row's
    /// [`InputModality`](crate::catalog::InputModality). [`MediaKind::as_str`]
    /// is also the word a model or a human reads for the kind.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum MediaKind ("media kind") {
        /// A picture.
        Image = "image",
        /// A document; in practice a PDF.
        File = "file",
        /// A sound recording.
        Audio = "audio",
        /// A video clip.
        Video = "video",
    }
}

/// Non-text input riding a user turn or a tool result. Bytes travel inline as
/// base64: every request re-sends history, and the session log must replay
/// without the original file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaPart {
    /// What sort of media it is; a model that does not take this kind gets a
    /// note in its place.
    pub kind: MediaKind,
    /// The MIME type, e.g. `image/png`.
    pub media_type: String,
    /// Base64, no `data:` prefix.
    pub data: String,
    /// Shown to the model when the part is dropped, and used as a filename.
    pub name: String,
}

/// Input to the model in the user's seat: what the human typed, and also what
/// the loop sends on their behalf (steering, the turn guard's nudge, a
/// compaction summary).
///
/// Build one with [`UserMessage::new`] (or [`Message::user`]); fields may be
/// added, so a struct literal outside haest-core does not compile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct UserMessage {
    /// The text, always: media is additive, so every text-only reader stays right.
    pub content: String,
    /// Media attached to the turn ([`AgentHooks::attach_media`](crate::AgentHooks::attach_media)).
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "known_media"
    )]
    pub media: Vec<MediaPart>,
    /// Which of the loop's own messages this is, when the loop wrote it (a
    /// nudge); None for a person's input, steering and a host hook's
    /// continuation. A reader of what the
    /// person said goes past one ([`Message::from_loop`]). Written only
    /// when set.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::words::lenient_opt"
    )]
    pub nudge: Option<Nudge>,
}

/// Web searches the PROVIDER ran inside a call (a server tool, not a haest tool call).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WebSearchUse {
    /// How many searches ran.
    pub searches: u32,
    /// The pages the answer cited, each once, in first-cited order.
    pub sources: Vec<WebSource>,
}

/// One page a provider-side web search cited.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebSource {
    /// The page's URL.
    pub url: String,
    /// The page's title, when the provider sent one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// One model call's complete answer, as the [`Provider`](crate::Provider)
/// folded its stream into it.
///
/// A call that failed is an answer too: `stop_reason` [`StopReason::Error`]
/// and the reason in `error_message`, so every failure has one code path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "camelCase")]
pub struct AssistantMessage {
    /// The answer's blocks, in stream order. Read from a session file or an
    /// event, a block of a `type` a newer haest added is left out.
    #[serde(deserialize_with = "known_types")]
    pub content: Vec<AssistantPart>,
    /// The id of the provider that answered ([`Provider::id`](crate::Provider::id)).
    pub provider: String,
    /// The provider's model id, not the `provider:model` spec.
    pub model: String,
    /// What the call cost.
    pub usage: Usage,
    /// Why the call ended.
    #[serde(deserialize_with = "crate::words::lenient")]
    pub stop_reason: StopReason,
    /// Why the call failed, when `stop_reason` is [`StopReason::Error`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    /// What sort of failure it was, when the provider could tell: set with
    /// `error_message`, never without it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::words::lenient_opt"
    )]
    pub error_kind: Option<ErrorKind>,
    /// Opaque provider state that must round-trip on the next request to the
    /// SAME provider (e.g. OpenRouter `reasoning_details`). Dropped for any other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_data: Option<Value>,
    /// The web searches the provider ran during the call; None when there were none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_search: Option<WebSearchUse>,
    /// Kept from the human: the reply to the quiet nudge that called no
    /// tool ([`Nudge::Quiet`]). It stays in history for the model; a reader
    /// of the answer that ended the turn goes past it ([`last_answer`]).
    /// Written only when set.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
}

impl AssistantMessage {
    /// The empty message every adapter folds its stream into: no content, no
    /// usage, `stop_reason` [`StopReason::EndTurn`].
    pub fn start(provider: &str, model: &str) -> Self {
        Self {
            content: Vec::new(),
            provider: provider.to_string(),
            model: model.to_string(),
            usage: Usage::default(),
            stop_reason: StopReason::EndTurn,
            error_message: None,
            error_kind: None,
            provider_data: None,
            web_search: None,
            hidden: false,
        }
    }

    /// The tool calls in this answer, in the order the model made them.
    pub fn tool_calls(&self) -> impl Iterator<Item = &ToolCall> {
        self.content.iter().filter_map(|p| match p {
            AssistantPart::ToolCall(c) => Some(c),
            _ => None,
        })
    }

    /// All text parts joined with nothing between them; thinking and tool
    /// calls are left out.
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|p| match p {
                AssistantPart::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("")
    }
}

/// The answer to one [`ToolCall`], as history keeps it and the model reads it.
///
/// Built from a tool's [`ToolOutput`](crate::ToolOutput); the host-only parts
/// of that output (`result`, `title`, costs) are not kept here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResultMessage {
    /// The [`ToolCall::id`] this answers.
    pub tool_call_id: String,
    /// The [`ToolCall::name`] this answers.
    pub tool_name: String,
    /// What the model reads.
    pub content: String,
    /// The call failed; `content` says why.
    pub is_error: bool,
    /// Images or documents the model should see, not read about.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "known_media"
    )]
    pub media: Vec<MediaPart>,
}

/// One entry of a conversation's history.
///
/// Serialized with a `role` tag: `"user"`, `"assistant"`, `"tool"` or
/// `"tool_change"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
pub enum Message {
    /// Input in the user's seat.
    User(UserMessage),
    /// A model call's answer.
    Assistant(AssistantMessage),
    /// The answer to one tool call.
    Tool(ToolResultMessage),
    /// A change to the tools the model may call, for a model that takes
    /// them mid-conversation; every other provider leaves it out.
    #[serde(rename = "tool_change")]
    ToolChange(ToolChangeMessage),
}

impl Message {
    /// A user message with `text` and no media ([`UserMessage::new`]).
    pub fn user(text: impl Into<String>) -> Self {
        Message::User(UserMessage::new(text))
    }
}

impl UserMessage {
    /// A message with `text`, no media, not the loop's own.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            content: text.into(),
            media: Vec::new(),
            nudge: None,
        }
    }

    /// This message with `media` attached.
    #[must_use]
    pub fn with_media(mut self, media: Vec<MediaPart>) -> Self {
        self.media = media;
        self
    }
}

#[cfg(test)]
mod tests;
