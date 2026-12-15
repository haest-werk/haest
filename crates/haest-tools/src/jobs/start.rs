//! Starting a job: a plain one ([`JobHub::start`]) or a Monitor
//! ([`JobHub::monitor`]), each on a task of its own.

use std::time::Duration;

use haest_core::tool::ToolContext;
use tokio_util::sync::CancellationToken;

use super::{Job, JobHub, MAX_JOBS, NewJob, monitor::Monitor, task::run};

/// Why [`JobHub::start`] started nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum JobError {
    /// As many jobs run as one hub allows ([`MAX_JOBS`]): the model stops one
    /// first.
    #[error("{max} background jobs are already running; TaskStop one first")]
    TooMany {
        /// How many may run at once.
        max: usize,
    },
    /// Called outside a tokio runtime: a job runs on a task of its own.
    #[error("background jobs need a tokio runtime")]
    NoRuntime,
}

impl JobHub {
    /// Start `job`'s command in the context's `cwd`, through its workspace
    /// ([`Workspace::shell_streaming`](haest_core::Workspace::shell_streaming));
    /// it runs until it exits or is killed, with no timeout.
    ///
    /// One a Bash call yielded (T93) has the call's timeout: past it, it
    /// is killed and ends [`JobStatus::TimedOut`](super::JobStatus::TimedOut).
    ///
    /// # Errors
    ///
    /// [`JobError::TooMany`] when [`MAX_JOBS`] already run,
    /// [`JobError::NoRuntime`] when there is no tokio runtime to run the job on.
    pub fn start(&self, job: NewJob, ctx: &ToolContext) -> Result<Job, JobError> {
        self.begin(job, ctx, None)
    }

    /// [`start`](Self::start) `job` as a Monitor: each line it prints is
    /// told as it comes, to the agent that started it, and it is killed
    /// once it has run `timeout`. Never detached: a Monitor ends with haest.
    pub(crate) fn monitor(
        &self,
        job: NewJob,
        timeout: Duration,
        ctx: &ToolContext,
    ) -> Result<Job, JobError> {
        self.begin(job.with_timeout(timeout), ctx, Some(Monitor::new(timeout)))
    }

    fn begin(
        &self,
        job: NewJob,
        ctx: &ToolContext,
        monitor: Option<Monitor>,
    ) -> Result<Job, JobError> {
        let (command, description, muted, timeout) = job.into_parts();
        let rt =
            tokio::runtime::Handle::try_current().map_err(|_no_runtime| JobError::NoRuntime)?;
        let shared = self.shared();
        let stop = CancellationToken::new();
        let job = {
            let mut jobs = shared.lock_jobs();
            if jobs.running().len() >= MAX_JOBS {
                return Err(JobError::TooMany { max: MAX_JOBS });
            }
            let owner = ctx.subagent().map(String::from);
            let job = jobs.add(command, description, stop.clone(), owner, monitor, muted);
            shared.running.put(jobs.running());
            job
        };
        rt.spawn(run(
            shared.clone(),
            ctx.workspace().clone(),
            job.clone(),
            ctx.cwd().to_path_buf(),
            stop,
            timeout,
        ));
        // After the spawn, so a job in the table runs to its end whatever
        // `on_change` does. Its set was put above, before its end's: a job
        // that ends first is folded into the newer set (`JobEvents::on_exit`
        // says so).
        shared.report_running();
        Ok(job)
    }
}
