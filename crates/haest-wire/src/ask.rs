//! [`Question`]: what an [`Outbound::Ask`](crate::Outbound::Ask) frame
//! carries, and the [`AskKind`] word that says what it asks.

use serde::{Deserialize, Serialize};

use crate::words::{lenient, word_enum};

word_enum! {
    /// What a terminal's [`Question`] asks of the human: the words of the
    /// terminal status's `kind` (OSC 7501). A peer draws each as it sees
    /// fit: an approval as the alarm it is, a question plainly. More kinds
    /// may come: a `match` has a `_` arm, and a word this haest does not
    /// know reads as [`Permission`](Self::Permission), the alarming one.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum AskKind ("ask kind", unknown = Permission) {
        /// Leave to run a tool call: an approval. What a frame with no
        /// `kind` asks, as does every question a haest of 0.11.1 or older
        /// sent, which cannot say which it asks.
        #[default]
        Permission = "permission",
        /// An answer the human types (an ANVIL block's, a picker's), which
        /// warns of nothing.
        Question = "question",
    }
}

impl AskKind {
    /// Whether a question of this kind warns the human: every kind but a
    /// [`Question`](Self::Question) does, an approval and any kind a newer
    /// haest-wire adds alike. A peer draws one that warns as an alarm, and
    /// one that does not plainly.
    ///
    /// ```
    /// use haest_wire::AskKind;
    ///
    /// assert!(AskKind::Permission.warns());
    /// assert!(!AskKind::Question.warns());
    /// ```
    pub fn warns(self) -> bool {
        self != AskKind::Question
    }
}

/// A question a terminal asks the human, answered there: what an
/// [`Outbound::Ask`](crate::Outbound::Ask) frame carries. Made with
/// [`Question::new`]; it may gain fields, so a pattern ends in `..`.
///
/// ```
/// use haest_wire::{AskKind, Outbound, Question};
///
/// let pick = Outbound::Ask(Question::new("Which color? 1-3: ", AskKind::Question));
/// let line = serde_json::to_string(&pick)?;
/// assert_eq!(line, r#"{"type":"ask","text":"Which color? 1-3: ","kind":"question"}"#);
///
/// // An approval's kind is the one a frame without a kind reads as.
/// let allow = Question::new("Allow Bash? ", AskKind::Permission).with_approval(3);
/// let line = serde_json::to_string(&Outbound::Ask(allow))?;
/// assert_eq!(line, r#"{"type":"ask","text":"Allow Bash? ","approval":3}"#);
/// let Outbound::Ask(read) = serde_json::from_str(&line)? else { unreachable!() };
/// assert_eq!((read.kind, read.approval), (AskKind::Permission, Some(3)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Question {
    /// The question.
    pub text: String,
    /// The approval ask this question is the terminal's side of (a
    /// conversation at a terminal also puts its approval asks to its peers):
    /// that ask's `approval_answered` or `approval_withdrawn` ends this
    /// question too. None: a question only the terminal asks, an approval
    /// nobody else may answer among them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<u64>,
    /// What it asks, so a peer draws it as the terminal does. Absent on the
    /// wire: [`AskKind::Permission`], which an approval writes as nothing, so
    /// its line is the line it was before the field.
    #[serde(
        default,
        skip_serializing_if = "is_permission",
        deserialize_with = "lenient"
    )]
    pub kind: AskKind,
}

impl Question {
    /// The question `text`, asking `kind`, naming no approval ask:
    /// [`with_approval`](Self::with_approval) names the one it is the other
    /// side of.
    pub fn new(text: impl Into<String>, kind: AskKind) -> Self {
        Self {
            text: text.into(),
            approval: None,
            kind,
        }
    }

    /// The same question, the terminal's side of approval ask `ask`.
    #[must_use]
    pub fn with_approval(mut self, ask: u64) -> Self {
        self.approval = Some(ask);
        self
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_permission(kind: &AskKind) -> bool {
    *kind == AskKind::Permission
}
