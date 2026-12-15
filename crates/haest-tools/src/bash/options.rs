//! [`BashOptions`]: what a host sets on the Bash tool.

use std::time::Duration;

use super::{BASH_MAX_TIMEOUT, BASH_TIMEOUT};
use crate::jobs::JobHub;

/// What a host sets on the Bash tool.
///
/// The default: a [`BASH_TIMEOUT`] timeout, [`BASH_MAX_TIMEOUT`] at most, no
/// background jobs. haest-runtime sets both from haest's `[timeouts] bash`
/// and `bash_max`.
///
/// ```
/// use std::time::Duration;
///
/// use haest_tools::{BashOptions, BashTool, JobHub, NoInbox};
///
/// let jobs = JobHub::new(NoInbox);
/// let bash = BashTool::new(
///     BashOptions::default()
///         .with_default_timeout(Duration::from_secs(30))
///         .with_jobs(jobs.clone()),
/// );
/// # let _ = bash;
/// ```
#[derive(Debug, Clone)]
pub struct BashOptions {
    pub(super) default_timeout: Duration,
    pub(super) max_timeout: Duration,
    pub(super) jobs: Option<JobHub>,
    pub(super) yield_time: Duration,
    pub(super) guidance: bool,
    pub(super) monitor: bool,
    pub(super) task_stop_offered: bool,
}

impl Default for BashOptions {
    fn default() -> Self {
        Self {
            default_timeout: BASH_TIMEOUT,
            max_timeout: BASH_MAX_TIMEOUT,
            jobs: None,
            yield_time: Duration::ZERO,
            guidance: false,
            monitor: false,
            task_stop_offered: false,
        }
    }
}

impl BashOptions {
    /// The timeout when a call names none (clamped to 1 s..the max timeout).
    #[must_use]
    pub fn with_default_timeout(mut self, timeout: Duration) -> Self {
        self.default_timeout = timeout;
        self
    }

    /// The most a call may ask for, in place of [`BASH_MAX_TIMEOUT`] (1 s at
    /// least). A sandbox workspace has a ceiling of its own: raise it to
    /// match (haest-workspace's `SandboxWorkspace::with_max_timeout`).
    #[must_use]
    pub fn with_max_timeout(mut self, timeout: Duration) -> Self {
        self.max_timeout = timeout;
        self
    }

    /// Background jobs on `jobs`: Bash takes `run_in_background` (its end
    /// is told with the end of what it printed, and TaskStop stops it,
    /// where the host offers one: [`with_task_stop_offered`](Self::with_task_stop_offered)).
    /// Without one, Bash has no background switch.
    #[must_use]
    pub fn with_jobs(mut self, jobs: JobHub) -> Self {
        self.jobs = Some(jobs);
        self
    }

    /// The yield (T93): a foreground call still running after this long
    /// keeps running as a background job and returns its start message,
    /// instead of holding the turn. It stays the model's call (T168): the
    /// job keeps the call's timeout, and the model awaits its end
    /// ([`JobHub::awaiting`]). Only with [`with_jobs`](Self::with_jobs),
    /// and never for a program's calls. Zero (the default) is off:
    /// foreground as always. haest-runtime sets it from `[timeouts]
    /// bash_yield` (default `BASH_YIELD`).
    #[must_use]
    pub fn with_yield(mut self, yield_time: Duration) -> Self {
        self.yield_time = yield_time;
        self
    }

    /// The job hub, if any.
    pub fn jobs(&self) -> Option<&JobHub> {
        self.jobs.as_ref()
    }

    /// Whether Bash's tool description asks for the `description` parameter
    /// on every call and,
    /// with background jobs on, teaches waiting: a command that waits for a
    /// condition runs in the background, never a foreground sleep. Off by
    /// default, which keeps haest 0.8.0's text;
    /// haest-runtime sets it from haest's `tool_guidance`.
    #[must_use]
    pub fn with_guidance(mut self, on: bool) -> Self {
        self.guidance = on;
        self
    }

    /// Whether, with a job hub, [`builtin_tools`](crate::builtin_tools)
    /// adds Monitor after Bash: a background command whose every
    /// output line reaches the agent that started it as a message. Off by
    /// default; haest-runtime sets it from haest's `monitor`.
    #[must_use]
    pub fn with_monitor(mut self, on: bool) -> Self {
        self.monitor = on;
        self
    }

    /// Whether the agents that call this Bash can call TaskStop beside it
    /// (a host's [`BuiltinOptions::with_task_stop`](crate::BuiltinOptions::with_task_stop),
    /// or a subagent hub's own, [`task_stop_tool`](crate::task_stop_tool)):
    /// only then does a background job's start message say to stop it with
    /// TaskStop. Off by default: a start message that names a tool the
    /// model cannot call sends it looking for one (T168). haest-runtime
    /// turns it on where its agents have TaskStop.
    #[must_use]
    pub fn with_task_stop_offered(mut self, offered: bool) -> Self {
        self.task_stop_offered = offered;
        self
    }

    /// The job hub Monitor watches on, when it is on.
    pub(crate) fn monitor_jobs(&self) -> Option<&JobHub> {
        self.jobs.as_ref().filter(|_| self.monitor)
    }
}
