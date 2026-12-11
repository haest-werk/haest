//! What the loop itself put in a history, apart from what a person and the
//! model said: a user message it wrote ([`UserMessage::nudge`]) and an
//! answer kept from the human ([`AssistantMessage::hidden`]). A reader of
//! "the answer that ended the turn" goes past both ([`last_answer`]).

use super::{AssistantMessage, Message, UserMessage};

crate::word_enum! {
    /// Which of the loop's own user messages one is
    /// ([`UserMessage::nudge`]). A person reads each as a notice
    /// ([`LoopEvent::Guard`](crate::LoopEvent::Guard)), never as their own
    /// input.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum Nudge ("nudge") {
        /// The turn guard's reminder or the wind-down notice
        /// ([`threshold`](crate::threshold)).
        Guard = "guard",
        /// The one re-prompt after a reply the human could not see.
        EmptyReprompt = "empty_reprompt",
        /// The one quiet nudge at a real end, for a model the catalog opts
        /// in ([`ModelFacts::nudge_text_end`](crate::catalog::ModelFacts::nudge_text_end)).
        Quiet = "quiet",
    }
}

/// A kind a newer haest added reads as [`Nudge::Guard`]: still the loop's
/// own message, never a person's.
impl crate::words::Unknown for Nudge {
    const UNKNOWN: Self = Nudge::Guard;
}

impl UserMessage {
    /// A user message the loop writes itself: `text`, as `nudge`.
    pub(crate) fn nudged(text: impl Into<String>, nudge: Nudge) -> Self {
        Self {
            nudge: Some(nudge),
            ..Self::new(text)
        }
    }
}

impl Message {
    /// Whether the loop put this message in, not a person or a shown
    /// answer: one of its nudges, or an answer kept from the human.
    pub fn from_loop(&self) -> bool {
        match self {
            Message::User(u) => u.nudge.is_some(),
            Message::Assistant(a) => a.hidden,
            _ => false,
        }
    }
}

/// The answer that ended the turn `history` ends with: its last message
/// past the loop's own ([`Message::from_loop`]), when that is an answer.
/// None when the history ends any other way (a person's message, a tool
/// result).
///
/// ```
/// use haest_core::{AssistantMessage, AssistantPart, Message, UserMessage, messages::{Nudge, last_answer}};
///
/// let mut answer = AssistantMessage::start("p", "m");
/// answer.content.push(AssistantPart::text("Here it is."));
/// // The loop's quiet nudge, and the reply to it it kept from the human.
/// let mut nudge = UserMessage::new("Act, or reply with nothing.");
/// nudge.nudge = Some(Nudge::Quiet);
/// let mut kept = AssistantMessage::start("p", "m");
/// kept.hidden = true;
/// let history = vec![
///     Message::user("question"),
///     Message::Assistant(answer),
///     Message::User(nudge),
///     Message::Assistant(kept),
/// ];
/// assert_eq!(last_answer(&history).map(AssistantMessage::text).as_deref(), Some("Here it is."));
/// ```
pub fn last_answer(history: &[Message]) -> Option<&AssistantMessage> {
    match history.iter().rev().find(|m| !m.from_loop()) {
        Some(Message::Assistant(answer)) => Some(answer),
        _ => None,
    }
}

/// The text of the last answer in `messages` the human was shown, wherever
/// it stands (a run stopped in its tools ends on their results); empty
/// with none. A reply the loop kept from them is never it.
pub(crate) fn last_shown_text(messages: &[Message]) -> String {
    (messages.iter().rev())
        .find_map(|m| match m {
            Message::Assistant(a) if !a.hidden => Some(a.text()),
            _ => None,
        })
        .unwrap_or_default()
}
