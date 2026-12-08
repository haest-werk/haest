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
    pub(super) guidance: bool,
}

impl Default for BashOptions {
    fn default() -> Self {
        Self {
            default_timeout: BASH_TIMEOUT,
            max_timeout: BASH_MAX_TIMEOUT,
            jobs: None,
            guidance: false,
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

    /// Background jobs on `jobs`: Bash takes `run_in_background`, and
    /// [`builtin_tools`](crate::builtin_tools) adds BashOutput and KillShell.
    /// Without one, neither.
    #[must_use]
    pub fn with_jobs(mut self, jobs: JobHub) -> Self {
        self.jobs = Some(jobs);
        self
    }

    /// The job hub, if any.
    pub fn jobs(&self) -> Option<&JobHub> {
        self.jobs.as_ref()
    }

    /// Whether the description teaches waiting, with background jobs on: a
    /// command that waits for a condition runs in the background, never a
    /// foreground sleep. Off by default, which keeps haest 0.8.0's text;
    /// haest-runtime sets it from haest's `tool_guidance`.
    #[must_use]
    pub fn with_guidance(mut self, on: bool) -> Self {
        self.guidance = on;
        self
    }
}
