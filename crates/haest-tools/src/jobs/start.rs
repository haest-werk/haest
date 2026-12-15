//! Starting a job: a plain one ([`JobHub::start`]) or a Monitor
//! ([`JobHub::monitor`]), each on a task of its own.

use std::{sync::atomic::Ordering, time::Duration};

use haest_core::tool::{ToolContext, ToolError};
use tokio_util::sync::CancellationToken;

use super::{Job, JobHub, MAX_JOBS, NewJob, monitor::Monitor, task::run};

/// Why [`JobHub::start`] started nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum JobError {
    /// As many jobs run as one hub allows ([`MAX_JOBS`]): one has to end
    /// first. What the model is told says how it can make room.
    #[error("{max} background jobs are already running")]
    TooMany {
        /// How many may run at once.
        max: usize,
    },
    /// Called outside a tokio runtime: a job runs on a task of its own.
    #[error("background jobs need a tokio runtime")]
    NoRuntime,
}

impl JobHub {
    /// Whether the agents that start this hub's jobs can call TaskStop
    /// (a host's [`BuiltinOptions::with_task_stop`](crate::BuiltinOptions::with_task_stop),
    /// or a subagent hub's own, [`task_stop_tool`](crate::task_stop_tool)).
    /// Only then do a job's start message (Bash's, Monitor's), Monitor's
    /// description and the refusal of one job too many name it: a model
    /// sent to a tool it does not have gives up (T168). Off until set;
    /// haest-runtime sets it from the tools main is offered.
    pub fn set_task_stop_offered(&self, offered: bool) {
        self.shared().task_stop.store(offered, Ordering::Relaxed);
    }

    /// How the model stops job `id`, to end its start message: TaskStop,
    /// where it is offered
    /// ([`set_task_stop_offered`](Self::set_task_stop_offered)); else
    /// nothing.
    pub(crate) fn how_to_stop(&self, id: &str) -> String {
        if self.task_stop_offered() {
            format!(" Stop it with TaskStop (task_id \"{id}\").")
        } else {
            String::new()
        }
    }

    /// What the model is told when `e` started nothing: one job too many
    /// says how to make room, with TaskStop where it is offered, else by
    /// waiting for one to end.
    pub(crate) fn refused(&self, e: JobError) -> ToolError {
        let room = match e {
            JobError::TooMany { .. } if self.task_stop_offered() => "; TaskStop one first",
            JobError::TooMany { .. } => "; wait for one to end",
            JobError::NoRuntime => "",
        };
        ToolError::Failed(format!("{e}{room}"))
    }

    /// Whether TaskStop is offered
    /// ([`set_task_stop_offered`](Self::set_task_stop_offered)).
    pub(crate) fn task_stop_offered(&self) -> bool {
        self.shared().task_stop.load(Ordering::Relaxed)
    }

    /// Whether the host ends the run once its turn is over and nothing is
    /// due (print mode), which kills every job still running (T169). Then
    /// the start message of a job Bash starts with `run_in_background`,
    /// whose end nothing waits for (a server may never end), says that the
    /// run's end stops it and how to wait for a result instead, never that
    /// its exit will be told. A Monitor's and a yielded Bash call's say the
    /// same either way: their ends are awaited ([`awaiting`](Self::awaiting)).
    /// Off until set; haest-runtime sets it from its `BuildOptions`'
    /// `settles_when_idle`.
    pub fn set_settles_when_idle(&self, settles: bool) {
        self.shared()
            .settles_when_idle
            .store(settles, Ordering::Relaxed);
    }

    /// Whether the host ends the run once nothing is due
    /// ([`set_settles_when_idle`](Self::set_settles_when_idle)).
    pub(crate) fn settles_when_idle(&self) -> bool {
        self.shared().settles_when_idle.load(Ordering::Relaxed)
    }

    /// Start `job`'s command in the context's `cwd`, through its workspace
    /// ([`Workspace::shell_streaming`](haest_core::Workspace::shell_streaming));
    /// it runs until it exits or is killed. A job started here has no
    /// timeout: only the ones this crate starts for a Monitor and for a
    /// Bash call that yielded (T93) carry one, past which they are killed
    /// and end [`JobStatus::TimedOut`](super::JobStatus::TimedOut).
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
        self.begin(job.with_timeout(timeout), ctx, Some(Monitor::default()))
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
