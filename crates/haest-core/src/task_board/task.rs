//! What the board holds: a [`Task`], and what creating and changing one takes.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{tool::JsonMap, words::UnknownWord};

/// Where a task stands, written as a word: [`as_str`](Self::as_str) is the
/// word in the session file and in the model's task list (`in_progress`).
/// `FromStr` and serde take only the words this haest sets
/// ([`WORDS`](Self::WORDS)); a [`Task`] read from a session file keeps any
/// other as [`Unknown`](Self::Unknown), as [`from_word`](Self::from_word)
/// does.
///
/// ```
/// use haest_core::task_board::{Task, TaskStatus};
///
/// assert_eq!("in_progress".parse(), Ok(TaskStatus::InProgress));
/// assert!("cancelled".parse::<TaskStatus>().is_err());
///
/// let line = r#"{"id":"1","subject":"s","status":"cancelled","updatedAt":4}"#;
/// let task: Task = serde_json::from_str(line)?;
/// assert!(matches!(&task.status, TaskStatus::Unknown(word) if word.as_str() == "cancelled"));
/// assert_eq!(serde_json::to_value(&task)?["status"], "cancelled");
/// # Ok::<(), serde_json::Error>(())
/// ```
///
/// A caller cannot make an `Unknown` of its own, so none holds a word this
/// haest knows:
///
/// ```compile_fail
/// let done = haest_core::task_board::TaskStatus::Unknown("completed".into());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TaskStatus {
    /// Not started; every new task begins here.
    Pending,
    /// Being worked on now.
    InProgress,
    /// Done.
    Completed,
    /// A status a newer haest added (`cancelled`), as its session file has
    /// it. Kept as written, never read as one of the above (RS-INT-11): the
    /// model's list shows that word, so a task a newer haest closed is never
    /// a to-do the model takes up, and every save writes the word back.
    Unknown(TaskStatusWord),
}

impl TaskStatus {
    /// Every status this haest sets, in order.
    pub const ALL: &'static [TaskStatus] = &[Self::Pending, Self::InProgress, Self::Completed];
    /// Their words, in the order of [`Self::ALL`]: what `FromStr` takes.
    pub const WORDS: &'static [&'static str] = &["pending", "in_progress", "completed"];

    /// The status `word` names, as a session file's reader takes it: one this
    /// haest does not know kept as written ([`Unknown`](Self::Unknown)).
    ///
    /// ```
    /// use haest_core::task_board::TaskStatus;
    ///
    /// assert_eq!(TaskStatus::from_word("completed"), TaskStatus::Completed);
    /// assert_eq!(TaskStatus::from_word("cancelled").as_str(), "cancelled");
    /// ```
    pub fn from_word(word: &str) -> Self {
        word.parse()
            .unwrap_or_else(|_| Self::Unknown(TaskStatusWord(word.into())))
    }

    /// The word it is written as.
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
impl fmt::Display for TaskStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

/// What a [`TaskStatus::Unknown`] holds: a status word this haest does not
/// know, as written. Only [`TaskStatus::from_word`] (and so a session file's
/// reader) makes one, so it never holds one of [`TaskStatus::WORDS`]: an
/// `Unknown` is never a status this haest knows under another name.
///
/// ```
/// use haest_core::task_board::TaskStatus;
///
/// let newer = TaskStatus::from_word("cancelled");
/// assert!(matches!(&newer, TaskStatus::Unknown(word) if word.as_str() == "cancelled"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TaskStatusWord(String);

impl TaskStatusWord {
    /// The word, as written.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The word; a width pads it.
impl fmt::Display for TaskStatusWord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.0)
    }
}

impl FromStr for TaskStatus {
    type Err = UnknownWord;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let known = Self::ALL.iter().find(|v| v.as_str() == s);
        known.cloned().ok_or_else(|| UnknownWord {
            what: "task status",
            word: s.to_string(),
            expected: Self::WORDS,
        })
    }
}

impl Serialize for TaskStatus {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for TaskStatus {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let word = String::deserialize(d)?;
        word.parse().map_err(serde::de::Error::custom)
    }
}

/// A task's status as a session file has it ([`TaskStatus::from_word`]).
/// Only a value that is not a string is refused.
fn status_as_written<'de, D: Deserializer<'de>>(d: D) -> Result<TaskStatus, D::Error> {
    Ok(TaskStatus::from_word(&String::deserialize(d)?))
}

/// One task on the list, in Claude Code's shape (camelCase on the wire).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    /// The board's counter as text ("1", "2", ...).
    pub id: String,
    /// What to do, in a line.
    pub subject: String,
    /// The details, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Present-continuous label shown while in_progress ("Running tests").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_form: Option<String>,
    /// Where it stands.
    #[serde(deserialize_with = "status_as_written")]
    pub status: TaskStatus,
    /// The ids that must finish before this one.
    #[serde(default)]
    pub blocked_by: Vec<String>,
    /// The ids waiting on this one (the other end of `blocked_by`).
    #[serde(default)]
    pub blocks: Vec<String>,
    /// Who works on it, free text, if the model named anyone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Arbitrary key-value data the creator attached (Claude Code's
    /// `metadata`): a JSON object, shown by TaskGet; absent when none
    /// was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<JsonMap>,
    /// When it last changed, by the board's clock (ms since the epoch).
    pub updated_at: u64,
    /// When it was last marked completed; never cleared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<u64>,
}

/// What an update may set: a status, or removing the task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchStatus {
    /// Move the task to this status.
    Set(TaskStatus),
    /// Remove the task, and every link to it from the others.
    Deleted,
}

/// A change to one task ([`TaskBoard::update`](super::TaskBoard::update)). Only the fields that are
/// `Some` change; an absent field leaves the task's value alone. The `add_*`
/// lists add links and never remove one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TaskPatch {
    /// A new subject.
    pub subject: Option<String>,
    /// A new description.
    pub description: Option<String>,
    /// A new present-continuous label.
    pub active_form: Option<String>,
    /// A new status, or [`PatchStatus::Deleted`].
    pub status: Option<PatchStatus>,
    /// A new owner.
    pub owner: Option<String>,
    /// Ids that must finish before this task (both ends get the link).
    pub add_blocked_by: Vec<String>,
    /// Ids that wait on this task (both ends get the link).
    pub add_blocks: Vec<String>,
}

/// A refusal the model can correct. The text is for the model: an unknown id
/// lists the ids that exist.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TaskError {
    /// No task has this id.
    #[error("no task \"{id}\"; existing ids: {}", existing_ids(existing))]
    UnknownId {
        /// The id, as given.
        id: String,
        /// The ids there are, in list order.
        existing: Vec<String>,
    },
    /// A task named as blocking itself.
    #[error("task {id} cannot block itself")]
    BlocksItself {
        /// The task's id.
        id: String,
    },
    /// Every id has been handed out: a task had the id `u64::MAX` (most
    /// likely a hand-edited session file), and ids are never reused.
    #[error("task ids have run out; no new task can be created")]
    IdsExhausted,
}

fn existing_ids(ids: &[String]) -> String {
    if ids.is_empty() {
        "none".into()
    } else {
        ids.join(", ")
    }
}

/// What [`TaskBoard::create`](super::TaskBoard::create) needs to make a task.
#[derive(Debug, Clone, Default)]
pub struct NewTask {
    /// What to do, in a line.
    pub subject: String,
    /// The details, if any.
    pub description: Option<String>,
    /// Present-continuous label shown while in_progress ("Running tests").
    pub active_form: Option<String>,
    /// Arbitrary key-value data to attach, if any (must be a JSON object).
    pub metadata: Option<JsonMap>,
}
