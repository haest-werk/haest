//! [`NewJob`]: what [`JobHub::start`](super::JobHub::start) starts.

use std::time::Duration;

/// A background job to start: its command line and what it is for.
///
/// The command comes first and alone ([`NewJob::new`]), the description by
/// name ([`with_description`](Self::with_description)), so one cannot be
/// passed for the other.
///
/// ```
/// use haest_tools::NewJob;
///
/// let job = NewJob::new("cargo build").with_description("build");
/// assert_eq!((job.command(), job.description()), ("cargo build", "build"));
/// assert_eq!(NewJob::new("make").description(), "make");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewJob {
    command: String,
    description: Option<String>,
    /// T93's yield path: the exit notice is held in the entry instead of
    /// told, until [`JobHub::unmute`](super::JobHub::unmute) says the job
    /// outlived its foreground call (finished in-window: told inline already).
    muted: bool,
    /// A Monitor's, or a yielded Bash call's (T168): it is killed once it
    /// has run this long, and its end told as timed out. None: it runs
    /// until it exits or is stopped.
    timeout: Option<Duration>,
}

impl NewJob {
    /// `command`, run through the workspace's shell; described as itself.
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            description: None,
            muted: false,
            timeout: None,
        }
    }

    /// The same job with its exit notice muted (see the field).
    #[must_use]
    pub(crate) fn with_muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    /// The same job, killed once it has run `timeout` (see the field).
    #[must_use]
    pub(crate) fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// The same job described as `description` (Bash passes the call's own).
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The command line.
    pub fn command(&self) -> &str {
        &self.command
    }

    /// What it is for: its description, else its command.
    pub fn description(&self) -> &str {
        self.description.as_deref().unwrap_or(&self.command)
    }

    /// Its command, its description, its muted flag and its timeout, moved
    /// out.
    pub(super) fn into_parts(self) -> (String, String, bool, Option<Duration>) {
        let description = self.description.unwrap_or_else(|| self.command.clone());
        (self.command, description, self.muted, self.timeout)
    }
}
