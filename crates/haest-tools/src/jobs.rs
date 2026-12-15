//! BACKGROUND SHELL JOBS: a command the model starts and does not wait for (a dev
//! server, a long build, a test watcher).
//!
//! A job runs through the conversation's workspace
//! ([`Workspace::shell_streaming`](haest_core::Workspace::shell_streaming)), so it works over ANY haest workspace: the
//! real one streams a detached process group's output as it comes, and killing
//! the job (KillShell, or the hub's last clone being dropped) takes down everything it
//! spawned; a workspace that cannot stream hands the output over when the job
//! ends. Whether a conversation offers jobs at all is the host's call
//! (haest-runtime offers none in the sandbox).
//!
//! Output is kept in a rolling buffer: the end-of-job notice carries its
//! unread end to the model (there is no read-back tool, T94 S5), and it
//! streams to [`JobEvents::on_output`] for the transcript. A host may read
//! the buffer itself with [`JobHub::take`]. Every start and stop hands the full set of running jobs to
//! [`JobEvents::on_change`] -- a snapshot, never a delta, and never an older
//! one after a newer one.
//!
//! A job that EXITS on its own tells the model through the host's
//! [`Inbox`](crate::Inbox), as a turn the human did not start. A job a
//! subagent started tells that subagent instead, while it runs, when the hub
//! is routed to the subagents ([`JobHub::set_subagents`]). A job the model killed
//! says nothing (it knows), nor does one killed at shutdown.
//!
//! EXPERIMENTAL: in a durable run, with durable files set
//! ([`JobHub::set_durable`]), a job is started detached instead: its output
//! goes to a file, it outlives haest, and a later process takes it on again
//! from the run's records ([`JobHub::adopt`]).
//!
//! Start from [`JobHub`]: the host makes one per conversation and hands it to
//! Bash through [`BashOptions::with_jobs`](crate::BashOptions::with_jobs).

mod durable;
mod entry;
mod events;
mod job;
mod monitor;
mod new_job;
mod start;
mod task;
mod tell;
#[cfg(test)]
pub(crate) mod tests;
mod yielded;

pub(crate) use durable::JobRecord;
pub use durable::{Adopted, DurableJobs, JOB_LEASE};
pub use events::{JobEvents, JobEventsRef, JobOutput, NoJobEvents};
pub use job::{Job, JobState, JobStatus};
pub(crate) use monitor::MAX_MONITOR_LINES;
pub use new_job::NewJob;
pub use start::JobError;

use std::{
    fmt,
    sync::{Arc, Mutex, atomic::AtomicBool},
};

use haest_core::{newest::Newest, run::RunKey, tool::ToolContext};

use crate::inbox::InboxRef;
use task::Shared;

/// What a job's starter is told of when it hears of the job: for a
/// subagent, only while its turn runs ([`JobHub::set_subagents`]); main always.
pub(crate) fn told_while(ctx: &ToolContext) -> &'static str {
    match ctx.subagent() {
        Some(_) => ", while your turn runs (after your final answer, main is told instead)",
        None => "",
    }
}

/// Rolling output kept per job, in bytes; older output is dropped from the front.
pub(crate) const MAX_BUFFER: usize = 1_000_000;
/// Jobs one hub runs at once; [`JobHub::start`] refuses one more.
pub const MAX_JOBS: usize = 8;
/// Finished jobs kept; older ones (and their up-to-1MB output) are forgotten.
pub const MAX_FINISHED: usize = 16;

/// What [`JobHub::take`] hands out.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Taken {
    /// The job as it stands.
    pub job: Job,
    /// Output new since the last take.
    pub fresh: String,
    /// Bytes that fell off the front of the buffer before they were taken.
    /// Bytes a cut of a durable run's job file dropped are not counted: the
    /// line the cut writes at the file's start tells of them.
    pub missed: usize,
}

/// One conversation's background jobs. The host makes one and hands it to the
/// Bash tool ([`BashOptions::with_jobs`](crate::BashOptions::with_jobs)).
///
/// A hub is a cheap handle: clones share the jobs. Dropping the LAST clone
/// kills every job still running; dropping any other clone does nothing.
/// [`JobHub::kill_all`] only CANCELS: each job's own task does the kill, on
/// the runtime. A host that exits calls it, then keeps the runtime up until
/// every killed job has an `exit_code` (a killed job leaves
/// [`JobHub::running`] at once, before its process is gone; the CLI's
/// `kill_jobs` waits this way), or the processes outlive it.
///
/// # Examples
///
/// ```
/// use haest_core::{fs::MemFs, tool::ToolContext};
/// use haest_tools::{JobHub, NewJob};
/// use haest_workspace::SandboxWorkspace;
/// use tokio::sync::mpsc::unbounded_channel;
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), haest_core::error::BoxError> {
/// // The host's inbox: here a queue it drains.
/// let (inbox, mut notices) = unbounded_channel::<String>();
/// let hub = JobHub::new(inbox);
/// let ctx = ToolContext::new("/", SandboxWorkspace::over(MemFs::new()));
/// let job = hub.start(NewJob::new("echo built").with_description("build"), &ctx)?;
/// assert_eq!(job.id, "b1");
///
/// // It exited on its own, so the model is told.
/// let notice = notices.recv().await.ok_or("no notice")?;
/// assert!(notice.contains("b1"));
/// let taken = hub.take("b1").ok_or("no job b1")?;
/// assert_eq!(taken.fresh, "built\n");
/// assert_eq!(taken.job.exit_code, Some(0));
/// // Read once: the next look has nothing new.
/// assert_eq!(hub.take("b1").ok_or("no job b1")?.fresh, "");
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct JobHub(Arc<Owner>);

/// What the hub's clones share; its drop is the last clone's, and kills
/// what runs. The jobs' tasks hold the [`Shared`] under it, never this.
struct Owner(Arc<Shared>);

impl Drop for Owner {
    fn drop(&mut self) {
        self.0.kill_all();
    }
}

impl JobHub {
    /// A hub with no jobs yet. Exit notices go to `inbox` (Bash tells the
    /// model it will be told): the inbox itself, or an `Arc` of one the host
    /// keeps too.
    pub fn new(inbox: impl Into<InboxRef>) -> Self {
        Self(Arc::new(Owner(Arc::new(Shared {
            jobs: Mutex::default(),
            events: Mutex::new(JobEventsRef::new(NoJobEvents)),
            inbox: inbox.into(),
            running: Newest::new(),
            durable: Mutex::new(None),
            owed: Mutex::default(),
            live: Arc::new(()),
            agents: Mutex::new(None),
            task_stop: AtomicBool::new(false),
        }))))
    }

    /// `events` hears every start, output chunk and end from now on, for the
    /// host's transcript: this hub's and every clone's.
    pub fn set_events(&self, events: impl Into<JobEventsRef>) {
        self.shared().set_events(events.into());
    }

    /// A job a subagent of `agents` starts tells that subagent of its end
    /// while it runs (its next step reads it), and the inbox once it ended.
    /// Without it every notice goes to the inbox.
    ///
    /// The hub is held weakly: its own tools hold this job hub, and a
    /// strong hold back would keep both alive, and the jobs running, for
    /// good.
    pub fn set_subagents(&self, agents: &crate::SubagentHub) {
        *self.shared().agents() = Some(agents.downgrade());
    }

    fn shared(&self) -> &Arc<Shared> {
        &self.0.0
    }

    /// The jobs still running, in start order.
    pub fn running(&self) -> Vec<Job> {
        self.shared().running()
    }

    /// One of the conversation's turns begins (the host calls it as each
    /// starts): a job started from now on is that turn's. With `run`, the
    /// key of a durable run's turn (a resumed one included), every job that
    /// run started before is the turn's too, one another process started
    /// and this hub took on ([`adopt`](Self::adopt)) included.
    pub fn begin_turn(&self, run: Option<&RunKey>) {
        self.shared().lock_jobs().begin_turn(run);
    }

    /// Whether a job the current turn ([`begin_turn`](Self::begin_turn))
    /// started still runs: its end, still to come, is that turn's to wait
    /// on. False before the first turn.
    pub fn running_this_turn(&self) -> bool {
        self.shared().lock_jobs().running_this_turn()
    }

    /// Whether a Monitor still runs: its lines and its end are messages
    /// still to come. A host that waits for what is due (print mode) waits
    /// for it; each one ends by its timeout at the latest.
    pub fn monitoring(&self) -> bool {
        let jobs = self.shared().lock_jobs();
        jobs.monitoring()
    }

    /// Whether news the model awaits is still to come from a job (T168): a
    /// Monitor's lines and end ([`monitoring`](Self::monitoring)), or the
    /// end of a Bash call that yielded into a job (T93), whose result the
    /// model asked for. A host that waits for what is due (print mode)
    /// waits for it; each one ends by its own timeout at the latest. A job
    /// the model started with `run_in_background` never counts: a server
    /// may never end.
    pub fn awaiting(&self) -> bool {
        let jobs = self.shared().lock_jobs();
        jobs.awaiting()
    }

    /// The job `id` as it stands, running or ended; None when it is unknown
    /// or long forgotten ([`MAX_FINISHED`]).
    pub fn get(&self, id: &str) -> Option<Job> {
        let jobs = self.shared().lock_jobs();
        jobs.get(id).map(|e| e.job.clone())
    }

    /// Everything kept of a job's output, without marking it read.
    pub fn buffer(&self, id: &str) -> Option<String> {
        let jobs = self.shared().lock_jobs();
        jobs.get(id).map(|e| e.output.clone())
    }

    /// New output since the last call, and the job as it stands; None for an
    /// unknown id. What it returns counts as read (a durable run's job notes
    /// how far, for a later process that [adopts](Self::adopt) it; one that
    /// ended has then been read whole, and its files go; its end is known
    /// to the model then, so a notice of it still owed is told).
    pub fn take(&self, id: &str) -> Option<Taken> {
        let (taken, read, leftover, ended) = {
            let mut jobs = self.shared().lock_jobs();
            let e = jobs.get_mut(id)?;
            let taken = e.take();
            let ended = e.job.exit_code.is_some();
            let (mut read, mut leftover) = (None, None);
            if let Some(d) = e.detached.as_mut() {
                leftover = if ended { d.leftover.take() } else { None };
                if !ended || leftover.is_some() {
                    d.read_to = d.file_end;
                    let record = JobRecord::Read {
                        upto: d.file_end,
                        cuts: d.cuts,
                    };
                    read = Some((d.recorder.clone(), record));
                }
            }
            (taken, read, leftover, ended)
        };
        // Noted, not waited for: a read lost to a kill is read again.
        if let Some((recorder, record)) = read {
            let _ = recorder.note(&record);
        }
        if let Some(leftover) = leftover {
            leftover.remove();
        }
        if ended {
            self.shared().told(id);
        }
        Some(taken)
    }

    /// Stop job `id`: it is marked killed and its run is cancelled, which the
    /// workspace turns into killing its process group. False when the job is
    /// unknown or no longer running.
    pub fn kill(&self, id: &str) -> bool {
        self.shared().kill(id)
    }

    /// [`kill`](Self::kill) every running job. It returns before their
    /// processes are gone: see the type's docs for a host that exits.
    pub fn kill_all(&self) {
        self.shared().kill_all();
    }
}

impl fmt::Debug for JobHub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids: Vec<String> = self.running().into_iter().map(|j| j.id).collect();
        f.debug_struct("JobHub")
            .field("running", &ids)
            .finish_non_exhaustive()
    }
}
