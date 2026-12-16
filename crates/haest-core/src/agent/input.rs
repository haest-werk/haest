//! What a turn reads ([`TurnInput`]): one or more parts, each its own user
//! message, so input from different senders never shares one.

/// One part of a [`TurnInput`], or one input steered into a running turn
/// ([`AgentControl::steer`](crate::AgentControl::steer)): it lands as a user
/// message of its own.
///
/// A plain text converts to a [`Message`](Self::Message).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputPart {
    /// What one sender sent (the human, a background job's notice, another
    /// agent), as they sent it: a user message whose media the host's
    /// [`attach_media`](crate::AgentHooks::attach_media) attaches, told as
    /// [`LoopEvent::User`](crate::LoopEvent::User).
    Message(String),
    /// haest's own note about the input around it (that some of it was
    /// held, whose it is): a user message marked as the loop's own
    /// ([`Nudge::Guard`](crate::messages::Nudge::Guard)), no media, told as
    /// [`LoopEvent::Guard`](crate::LoopEvent::Guard), so the human reads it
    /// as a notice and never as their own message.
    Note(String),
}

impl InputPart {
    /// The part's text.
    pub fn text(&self) -> &str {
        match self {
            Self::Message(text) | Self::Note(text) => text,
        }
    }

    /// The part's text, the part consumed.
    pub fn into_text(self) -> String {
        match self {
            Self::Message(text) | Self::Note(text) => text,
        }
    }
}

impl From<String> for InputPart {
    fn from(text: String) -> Self {
        Self::Message(text)
    }
}

impl From<&str> for InputPart {
    fn from(text: &str) -> Self {
        Self::Message(text.to_string())
    }
}

impl From<&String> for InputPart {
    fn from(text: &String) -> Self {
        Self::Message(text.clone())
    }
}

/// What one turn reads ([`Agent::run`](crate::Agent::run)), in order: each
/// part lands as a user message of its own, so what different senders sent
/// is never one message. A plain text is one [`InputPart::Message`].
///
/// # Examples
///
/// The human's message, with a job's notice that arrived first, and
/// haest's note on why it waited:
///
/// ```
/// use haest_core::{InputPart, TurnInput};
///
/// let input = TurnInput::new()
///     .with_note("A job's notice haest held until you wrote:")
///     .with_message("<task-notification>...</task-notification>")
///     .with_message("what happened?");
/// assert_eq!(input.parts().len(), 3);
/// assert_eq!(input.parts()[2], InputPart::Message("what happened?".into()));
///
/// // A plain text is one message.
/// assert_eq!(TurnInput::from("hi").parts(), [InputPart::Message("hi".into())]);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TurnInput {
    parts: Vec<InputPart>,
}

impl TurnInput {
    /// An input with no part: a turn on it lands nothing, and begins on
    /// the history as it is.
    pub fn new() -> Self {
        Self::default()
    }

    /// The same, `text` added as a sender's message ([`InputPart::Message`]).
    #[must_use]
    pub fn with_message(mut self, text: impl Into<String>) -> Self {
        self.parts.push(InputPart::Message(text.into()));
        self
    }

    /// The same, `text` added as haest's own note ([`InputPart::Note`]).
    #[must_use]
    pub fn with_note(mut self, text: impl Into<String>) -> Self {
        self.parts.push(InputPart::Note(text.into()));
        self
    }

    /// The parts, in the order they land.
    pub fn parts(&self) -> &[InputPart] {
        &self.parts
    }

    /// Whether it holds no part.
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }
}

impl From<InputPart> for TurnInput {
    fn from(part: InputPart) -> Self {
        Self { parts: vec![part] }
    }
}

impl From<String> for TurnInput {
    fn from(text: String) -> Self {
        InputPart::from(text).into()
    }
}

impl From<&str> for TurnInput {
    fn from(text: &str) -> Self {
        InputPart::from(text).into()
    }
}

impl From<&String> for TurnInput {
    fn from(text: &String) -> Self {
        InputPart::from(text).into()
    }
}

/// A copy, as `String` takes a `&String`: a host that keeps its input
/// (to run again if no turn read it) hands in a reference.
impl From<&TurnInput> for TurnInput {
    fn from(input: &TurnInput) -> Self {
        input.clone()
    }
}

impl FromIterator<InputPart> for TurnInput {
    fn from_iter<I: IntoIterator<Item = InputPart>>(parts: I) -> Self {
        Self {
            parts: parts.into_iter().collect(),
        }
    }
}

impl Extend<InputPart> for TurnInput {
    fn extend<I: IntoIterator<Item = InputPart>>(&mut self, parts: I) {
        self.parts.extend(parts);
    }
}

impl IntoIterator for TurnInput {
    type Item = InputPart;
    type IntoIter = std::vec::IntoIter<InputPart>;

    fn into_iter(self) -> Self::IntoIter {
        self.parts.into_iter()
    }
}
