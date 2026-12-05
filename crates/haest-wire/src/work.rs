//! The conversation's work beside its turns, as the frames carry it: its
//! background jobs ([`JobInfo`], [`JobEnd`]) and its task list
//! ([`TaskInfo`], [`TaskState`]).

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::{
    UnknownWord,
    words::{lenient, word_enum},
};

/// A running background job, as [`Outbound::Jobs`](crate::Outbound::Jobs)
/// lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JobInfo {
    /// Its id, for `stop_job` and its output frames ("b1", "b2", ...).
    pub id: String,
    /// The command line, as the model gave it.
    pub command: String,
    /// What it is for, in short.
    pub description: String,
}

impl JobInfo {
    /// A job `id` running `command`, for `description`.
    pub fn new(
        id: impl Into<String>,
        command: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            command: command.into(),
            description: description.into(),
        }
    }
}

word_enum! {
    /// How a background job ended
    /// ([`Outbound::JobEnded`](crate::Outbound::JobEnded)). More may come: a
    /// `match` has a `_` arm. A word this haest does not know reads as
    /// `lost`: the job ended, how is not known here.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum JobEnd ("job end", unknown = Lost) {
        /// It exited on its own.
        Exited = "exited",
        /// It was stopped (`stop_job`, KillShell, the conversation ending).
        Killed = "killed",
        /// A durable turn's job no process held for its lease, so it killed
        /// itself.
        Expired = "expired",
        /// It ended while no process held it; how is not known.
        Lost = "lost",
    }
}

/// A background job ended: what an
/// [`Outbound::JobEnded`](crate::Outbound::JobEnded) frame carries. Made
/// with [`JobEnded::new`]; it may gain fields, so a pattern ends in `..`.
///
/// ```
/// use haest_wire::{JobEnd, JobEnded, Outbound};
///
/// let ended = JobEnded::new("b1", JobEnd::Killed).with_code(137);
/// let line = serde_json::to_string(&Outbound::JobEnded(ended))?;
/// assert_eq!(line, r#"{"type":"job_ended","job":"b1","how":"killed","code":137}"#);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct JobEnded {
    /// The job's id.
    pub job: String,
    /// How it ended.
    #[serde(deserialize_with = "lenient")]
    pub how: JobEnd,
    /// Its exit code, when known (a killed job's: the code its kill left,
    /// e.g. 137).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
}

impl JobEnded {
    /// Background job `job` ended as `how` says, its exit code unknown
    /// until [`with_code`](Self::with_code) gives it.
    pub fn new(job: impl Into<String>, how: JobEnd) -> Self {
        Self {
            job: job.into(),
            how,
            code: None,
        }
    }

    /// The same, with exit code `code`.
    #[must_use]
    pub fn with_code(mut self, code: i32) -> Self {
        self.code = Some(code);
        self
    }
}

/// Where a task stands ([`TaskInfo`]), written as a word: [`as_str`](Self::as_str)
/// is the word in the frame (`in_progress`). `FromStr` and serde take only
/// the words this haest knows; a [`TaskInfo`] read from a frame keeps any
/// other as [`Unknown`](Self::Unknown).
///
/// ```
/// use haest_wire::{TaskInfo, TaskState};
///
/// assert_eq!("in_progress".parse(), Ok(TaskState::InProgress));
/// assert!("cancelled".parse::<TaskState>().is_err());
///
/// let task: TaskInfo = serde_json::from_str(r#"{"id":"1","subject":"s","status":"cancelled"}"#)?;
/// assert_eq!(task.status, TaskState::Unknown("cancelled".into()));
/// assert_eq!(task.status.as_str(), "cancelled");
/// # Ok::<(), serde_json::Error>(())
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
    /// and a frame passed on says it again. It holds no word this haest
    /// knows.
    Unknown(String),
}

impl TaskState {
    /// The words this haest knows, in the order of the variants.
    const WORDS: &'static [&'static str] = &["pending", "in_progress", "completed"];

    /// The state `word` names, as a frame's reader takes it: one this haest
    /// does not know kept as written ([`Unknown`](Self::Unknown)).
    ///
    /// ```
    /// use haest_wire::TaskState;
    ///
    /// assert_eq!(TaskState::from_word("completed"), TaskState::Completed);
    /// assert_eq!(TaskState::from_word("cancelled"), TaskState::Unknown("cancelled".into()));
    /// ```
    pub fn from_word(word: &str) -> Self {
        word.parse().unwrap_or_else(|_| Self::Unknown(word.into()))
    }

    /// The word on the wire, as `Display` writes it.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Unknown(word) => word,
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
        match s {
            "pending" => Ok(Self::Pending),
            "in_progress" => Ok(Self::InProgress),
            "completed" => Ok(Self::Completed),
            _ => Err(UnknownWord {
                what: "task state",
                word: s.to_string(),
                expected: Self::WORDS,
            }),
        }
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
