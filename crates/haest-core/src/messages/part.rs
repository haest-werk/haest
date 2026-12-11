//! The parts of an [`AssistantMessage`](super::AssistantMessage): text,
//! thinking and tool calls.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// One block of an [`AssistantMessage`](super::AssistantMessage), in the order the model produced it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum AssistantPart {
    /// Text the model wrote for the human. Outside haest-core it is built
    /// with [`AssistantPart::text`] or [`AssistantPart::text_with_phase`]
    /// and matched with `..`: a field it gains later breaks no host.
    #[non_exhaustive]
    Text {
        /// The text.
        text: String,
        /// What the text is for, where the provider says: a progress note
        /// ([`TextPhase::Commentary`]) or the answer
        /// ([`TextPhase::FinalAnswer`]). None when it did not say, or said
        /// a word this haest does not know.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "crate::words::lenient_or_none"
        )]
        phase: Option<TextPhase>,
    },
    /// The model's reasoning, where the provider exposes it.
    Thinking {
        /// The reasoning as streamed; empty when the provider only sent a
        /// signature or a redacted payload.
        thinking: String,
        /// Opaque token that replays thinking on the next request to the SAME
        /// provider: Anthropic's signature, or OpenAI Responses' `encrypted_content`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
        /// Anthropic redacted thinking payload (replayed verbatim, never shown).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        redacted: Option<String>,
    },
    /// A tool the model asked to run.
    ToolCall(ToolCall),
}

impl AssistantPart {
    /// A [`Text`](Self::Text) part holding `text`, with no phase.
    ///
    /// ```
    /// use haest_core::AssistantPart;
    ///
    /// let part = AssistantPart::text("hello");
    /// assert!(matches!(part, AssistantPart::Text { text, phase: None, .. } if text == "hello"));
    /// ```
    pub fn text(text: impl Into<String>) -> Self {
        Self::text_with_phase(text, None)
    }

    /// A [`Text`](Self::Text) part holding `text`, marked `phase` (None: the
    /// provider did not say), for a provider whose API marks its text.
    ///
    /// ```
    /// use haest_core::{AssistantPart, TextPhase};
    ///
    /// let note = AssistantPart::text_with_phase("Reading the tests.", Some(TextPhase::Commentary));
    /// assert!(matches!(note, AssistantPart::Text { phase: Some(TextPhase::Commentary), .. }));
    /// ```
    pub fn text_with_phase(text: impl Into<String>, phase: Option<TextPhase>) -> Self {
        Self::Text {
            text: text.into(),
            phase,
        }
    }
}

crate::word_enum! {
    /// What a [`AssistantPart::Text`] is for, as the provider marked it:
    /// OpenAI Responses' `phase` on an assistant `message` item, which
    /// OpenAI's newer models and Muse models send and want back in history.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum TextPhase ("text phase") {
        /// A progress note: the model means to go on (call a tool, write
        /// more) before its turn ends.
        Commentary = "commentary",
        /// The answer that ends the model's turn.
        FinalAnswer = "final_answer",
    }
}

/// A tool call the model asked for.
///
/// The loop answers each one with exactly one [`ToolResultMessage`](super::ToolResultMessage) carrying
/// the same `id`, even when the turn is aborted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    /// The call's id, its own in the conversation; [`ToolResultMessage::tool_call_id`](super::ToolResultMessage::tool_call_id)
    /// repeats it. It is the provider's, unless the provider repeats an id
    /// an earlier call of the conversation had (one that numbers its calls
    /// per answer, `call_0` in every one): then the loop renames it with a
    /// suffix (`call_0-2`) as the call starts streaming, and the model
    /// reads that id from then on.
    pub id: String,
    /// The tool's name as the model wrote it; it may name no tool at all.
    pub name: String,
    /// The arguments. Arguments that were not valid JSON arrive as their raw
    /// text under the key `_unparsed`, and the loop answers the call with an
    /// error instead of running the tool.
    pub input: Map<String, Value>,
}
