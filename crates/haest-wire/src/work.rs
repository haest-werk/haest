//! The conversation's work beside its turns, as the frames carry it: its
//! background jobs ([`JobInfo`], [`JobEnd`]), its automations
//! ([`AutomationInfo`]) and its task list ([`TaskInfo`], [`TaskState`]).

mod tasks;

use serde::{Deserialize, Serialize};
pub use tasks::{TaskInfo, TaskState, TaskStateWord};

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

/// An automation, as [`Outbound::Automations`](crate::Outbound::Automations)
/// lists it: a rule that runs its steps when something happens.
///
/// ```
/// use haest_wire::{AutomationInfo, Outbound};
///
/// let mut red = AutomationInfo::new("red-ci");
/// red.runs = 2;
/// let line = serde_json::to_string(&Outbound::Automations { all: vec![red] })?;
/// assert_eq!(line, r#"{"type":"automations","all":[{"name":"red-ci","paused":false,"running":0,"runs":2}]}"#);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct AutomationInfo {
    /// Its name.
    pub name: String,
    /// What it is for, as whoever made it says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// It hears nothing until it is resumed.
    pub paused: bool,
    /// How many of its runs go on now.
    pub running: u64,
    /// How many runs it began.
    pub runs: u64,
    /// When it looks or fires next, in ms since the epoch, when that is
    /// known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<u64>,
}

impl AutomationInfo {
    /// The automation `name`, armed and never run.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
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
        /// It was stopped (`stop_job`, KillShell, the conversation ending),
        /// or killed when its own timeout ran out (a Monitor's, a Bash
        /// call's that yielded into a job).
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
#[serde(rename_all = "camelCase")]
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
