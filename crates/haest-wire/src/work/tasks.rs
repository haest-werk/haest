//! The conversation's task list, as the frames carry it: each task
//! ([`TaskInfo`]) and where it stands ([`TaskState`]).

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::UnknownWord;

/// Where a task stands ([`TaskInfo`]), written as a word: [`as_str`](Self::as_str)
/// is the word in the frame (`in_progress`). `FromStr` and serde take only
/// the words this haest knows ([`WORDS`](Self::WORDS)); a [`TaskInfo`] read
/// from a frame keeps any other as [`Unknown`](Self::Unknown), as
/// [`from_word`](Self::from_word) does.
///
/// ```
/// use haest_wire::{TaskInfo, TaskState};
///
/// assert_eq!("in_progress".parse(), Ok(TaskState::InProgress));
/// assert!("cancelled".parse::<TaskState>().is_err());
///
/// let task: TaskInfo = serde_json::from_str(r#"{"id":"1","subject":"s","status":"cancelled"}"#)?;
/// assert!(matches!(&task.status, TaskState::Unknown(word) if word.as_str() == "cancelled"));
/// assert_eq!(task.status.as_str(), "cancelled");
/// # Ok::<(), serde_json::Error>(())
/// ```
///
/// A caller cannot make an `Unknown` of its own, so none holds a word this
/// haest knows:
///
/// ```compile_fail
/// let done = haest_wire::TaskState::Unknown("completed".into());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TaskState {
    /// Not started.
    Pending,
    /// Being worked on now.
    InProgress,
    /// Done.
    Completed,
    /// A state a newer haest added (`cancelled`), as its frame has it. Kept
    /// as written, never read as one of the above (RS-INT-11): a reader shows
    /// that word, so a task a newer haest closed is never shown as a to-do,
    /// and a frame passed on says it again.
    Unknown(TaskStateWord),
}

impl TaskState {
    /// Every state this haest knows, in order.
    pub const ALL: &'static [TaskState] = &[Self::Pending, Self::InProgress, Self::Completed];
    /// Their words, in the order of [`Self::ALL`]: what `FromStr` takes.
    pub const WORDS: &'static [&'static str] = &["pending", "in_progress", "completed"];

    /// The state `word` names, as a frame's reader takes it: one this haest
    /// does not know kept as written ([`Unknown`](Self::Unknown)).
    ///
    /// ```
    /// use haest_wire::TaskState;
    ///
    /// assert_eq!(TaskState::from_word("completed"), TaskState::Completed);
    /// assert_eq!(TaskState::from_word("cancelled").as_str(), "cancelled");
    /// ```
    pub fn from_word(word: &str) -> Self {
        word.parse()
            .unwrap_or_else(|_| Self::Unknown(TaskStateWord(word.into())))
    }

    /// The word on the wire, as `Display` writes it.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Unknown(word) => word.as_str(),
        }
    }
}

/// The word; a width pads it (`{:12}`).
impl fmt::Display for TaskState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

impl FromStr for TaskState {
    type Err = UnknownWord;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let known = Self::ALL.iter().find(|v| v.as_str() == s);
        known.cloned().ok_or_else(|| UnknownWord {
            what: "task state",
            word: s.to_string(),
            expected: Self::WORDS,
        })
    }
}

impl Serialize for TaskState {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for TaskState {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let word = String::deserialize(d)?;
        word.parse().map_err(de::Error::custom)
    }
}

/// What a [`TaskState::Unknown`] holds: a state word this haest does not
/// know, as written. Only [`TaskState::from_word`] (and so a frame's reader)
/// makes one, so it never holds one of [`TaskState::WORDS`]: an `Unknown` is
/// never a state this haest knows under another name.
///
/// ```
/// use haest_wire::TaskState;
///
/// let newer = TaskState::from_word("cancelled");
/// assert!(matches!(&newer, TaskState::Unknown(word) if word.as_str() == "cancelled"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TaskStateWord(String);

impl TaskStateWord {
    /// The word, as written.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The word; a width pads it.
impl fmt::Display for TaskStateWord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.0)
    }
}

/// A task's state as a frame has it ([`TaskState::from_word`]). Only a value
/// that is not a string is refused.
fn state_as_written<'de, D: Deserializer<'de>>(d: D) -> Result<TaskState, D::Error> {
    Ok(TaskState::from_word(&String::deserialize(d)?))
}

/// One task on the conversation's list, as
/// [`Outbound::Tasks`](crate::Outbound::Tasks) carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TaskInfo {
    /// Its id on the list ("1", "2", ...).
    pub id: String,
    /// What to do, in a line.
    pub subject: String,
    /// Where it stands.
    #[serde(deserialize_with = "state_as_written")]
    pub status: TaskState,
    /// What is being done while it is in progress ("Running tests").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_form: Option<String>,
    /// The details, when the model gave any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The ids that must finish before this one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<String>,
    /// Who works on it, when the model named anyone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
}

impl TaskInfo {
    /// Task `id`, `subject`, standing at `status`; nothing else said.
    pub fn new(id: impl Into<String>, subject: impl Into<String>, status: TaskState) -> Self {
        Self {
            id: id.into(),
            subject: subject.into(),
            status,
            active_form: None,
            description: None,
            blocked_by: Vec::new(),
            owner: None,
        }
    }
}
