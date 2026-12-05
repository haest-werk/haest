//! The conversation's work beside its turns, as the frames carry it: its
//! background jobs ([`JobInfo`], [`JobEnd`]) and its task list
//! ([`TaskInfo`], [`TaskState`]).

use serde::{Deserialize, Serialize};

use crate::words::{lenient, word_enum};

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

word_enum! {
    /// Where a task stands ([`TaskInfo`]). In a frame, a word this haest
    /// does not know reads as `pending`: never claimed started or done.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum TaskState ("task state", unknown = Pending) {
        /// Not started.
        Pending = "pending",
        /// Being worked on now.
        InProgress = "in_progress",
        /// Done.
        Completed = "completed",
    }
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
    #[serde(deserialize_with = "lenient")]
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
