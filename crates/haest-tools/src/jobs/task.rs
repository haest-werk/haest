//! One job's own task: it runs the command through the workspace, streams its
//! output into the table, and reports the end (an exit notice to the inbox
//! when it exited on its own).
//!
//! A panic in the run (the workspace's own, or the
//! [`on_output`](super::JobEvents::on_output) it raises) still ends the job:
//! it is marked ended and reported, then the panic goes on.

use std::{
    mem,
    panic::{self, AssertUnwindSafe},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use futures::FutureExt;
use haest_core::{
    newest::Newest,
    workspace::{ExecOptions, OutputChunks, WorkspaceRef},
};
use tokio_util::sync::CancellationToken;

use super::{
    DurableJobs, Job, JobEventsRef, JobOutput, JobStatus,
    durable::JobRecord,
    entry::{Jobs, Leftover, Owed},
};
use crate::{agents::WeakHub, inbox::InboxRef};

/// A job has no timeout; this only keeps the deadline arithmetic finite.
const NO_DEADLINE: Duration = Duration::from_secs(365 * 24 * 60 * 60);
/// The exit code of a job whose run panicked: it ended, how is unknown.
const EXIT_UNKNOWN: i32 = -1;

/// What a hub and its jobs' tasks share.
pub(super) struct Shared {
    pub(super) jobs: Mutex<Jobs>,
    /// Set by `JobHub::set_events`; read (and the handle cloned) for every event.
    pub(super) events: Mutex<JobEventsRef>,
    pub(super) inbox: InboxRef,
    /// The running set after the latest start or end, put under the table's
    /// lock and handed to `on_change` with it released: in order, the
    /// newest last.
    pub(super) running: Newest<Vec<Job>>,
    /// EXPERIMENTAL: where a durable run's jobs keep their files; None:
    /// every job runs on pipes.
    pub(super) durable: Mutex<Option<DurableJobs>>,
    /// EXPERIMENTAL: the notices of durable run's jobs' ends the model has
    /// not taken in yet.
    pub(super) owed: Mutex<Vec<Owed>>,
    /// EXPERIMENTAL: one clone held by each durable run's job's watch while
    /// it runs (it holds its run's recorder).
    pub(super) live: Arc<()>,
    /// Where a subagent's job tells it of its end
    /// ([`JobHub::route_to`](super::JobHub::route_to)); None: the inbox.
    pub(super) agents: Mutex<Option<WeakHub>>,
}

/// The text the model gets, through the [`Inbox`](crate::Inbox), for a job
/// that exited on its own: which job, how it ended, and to read it with
/// BashOutput.
fn exit_notice(job: &Job) -> String {
    format!(
        "[Background job {} {}: {}]\nRead what it printed with BashOutput (bash_id \"{}\") if it matters for the task.",
        job.id,
        job.state(),
        job.command,
        job.id
    )
}

impl Shared {
    /// The listener, never called with a lock held: a handler may call the hub back.
    pub(super) fn events(&self) -> JobEventsRef {
        self.listener().clone()
    }

    /// Where every event goes from now on. The old listener is dropped once
    /// the lock is released: its drop is a host's code, and may call back.
    pub(super) fn set_events(&self, events: JobEventsRef) {
        let old = mem::replace(&mut *self.listener(), events);
        drop(old);
    }

    /// The listener's slot. Held only to swap the handle, never while a
    /// handler runs, so a poisoned one is a bug here.
    fn listener(&self) -> MutexGuard<'_, JobEventsRef> {
        self.events
            .lock()
            .expect("the job hub's listener lock poisoned")
    }

    /// The table, held until the guard drops. Never held while a handler
    /// or a job runs, so a poisoned one is a bug here.
    pub(super) fn lock_jobs(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().expect("the job hub's table lock poisoned")
    }

    pub(super) fn running(&self) -> Vec<Job> {
        self.lock_jobs().running()
    }

    /// Where a durable run's jobs keep their files. Held only to copy or
    /// swap them, so a poisoned lock is a bug here.
    pub(super) fn durable(&self) -> MutexGuard<'_, Option<DurableJobs>> {
        self.durable
            .lock()
            .expect("the job hub's durable lock poisoned")
    }

    /// The notices owed. Held only to add or take some, so a poisoned lock
    /// is a bug here.
    pub(super) fn lock_owed(&self) -> MutexGuard<'_, Vec<Owed>> {
        self.owed.lock().expect("the job hub's owed lock poisoned")
    }

    /// Where subagents' jobs are routed. Held only to set or upgrade the
    /// handle, so a poisoned lock is a bug here.
    pub(super) fn agents(&self) -> MutexGuard<'_, Option<WeakHub>> {
        self.agents
            .lock()
            .expect("the job hub's agents lock poisoned")
    }

    /// `notice` to the model: to `owner`, the subagent that started the job,
    /// while it runs; else to the inbox, where `owed`, a durable run's job's
    /// end, is noted told once the model takes it in. A subagent reads it at
    /// its next step, so it is noted told at once.
    pub(super) fn tell(&self, owner: Option<&str>, notice: String, owed: Option<Owed>) {
        let notice = match self.route(owner, notice) {
            Ok(()) => {
                if let Some(o) = owed {
                    // Noted, not waited for, as `told` does.
                    let _ = o.recorder.note(&JobRecord::Told);
                }
                return;
            }
            Err(notice) => notice,
        };
        self.lock_owed().extend(owed);
        self.inbox.submit(notice);
    }

    /// `notice` steered into the running subagent `owner`; given back when
    /// there is none (main's job, no routing, or the subagent has ended).
    /// The hub is upgraded under the lock and called after it.
    fn route(&self, owner: Option<&str>, notice: String) -> Result<(), String> {
        let Some(owner) = owner else {
            return Err(notice);
        };
        let hub = self.agents().as_ref().and_then(WeakHub::upgrade);
        match hub {
            Some(hub) => hub.tell_running(owner, notice),
            None => Err(notice),
        }
    }

    /// Job `id`'s end is known to the model (BashOutput said how it
    /// ended): a notice of it owed is told.
    pub(super) fn told(&self, id: &str) {
        let done: Vec<Owed> = {
            let mut owed = self.lock_owed();
            let (done, rest) = mem::take(&mut *owed).into_iter().partition(|o| o.id == id);
            *owed = rest;
            done
        };
        for o in done {
            // Noted, not waited for: one lost to a kill is told again.
            let _ = o.recorder.note(&JobRecord::Told);
        }
    }

    /// How far into its file the model read job `id`; None when it is not
    /// this hub's, or not a durable run's.
    pub(super) fn read_to(&self, id: &str) -> Option<u64> {
        let jobs = self.lock_jobs();
        jobs.get(id)?.detached.as_ref().map(|d| d.read_to)
    }

    /// Job `id`'s file was cut, at the workspace's `cuts`th cut of it: its
    /// offsets start over, the model has read none of it, and the buffer's
    /// end stands for `file_end` of it (the end of an ended job's file cut
    /// down to what the model has not read; 0 for a file the workspace cut
    /// back past its cap, which the watch reads from its start).
    pub(super) fn cut(&self, id: &str, file_end: u64, cuts: u64) {
        let mut jobs = self.lock_jobs();
        if let Some(d) = jobs.get_mut(id).and_then(|e| e.detached.as_mut()) {
            (d.file_end, d.read_to, d.cuts) = (file_end, 0, cuts);
        }
    }

    pub(super) fn kill(&self, id: &str) -> bool {
        let mut jobs = self.lock_jobs();
        match jobs.get_mut(id) {
            Some(e) if e.job.status == JobStatus::Running => {
                e.job.status = JobStatus::Killed;
                e.stop.cancel();
                true
            }
            _ => false,
        }
    }

    pub(super) fn kill_all(&self) {
        for job in self.running() {
            self.kill(&job.id);
        }
    }

    /// Keep `chunk` in job `id`'s buffer; the job as it stands then.
    fn append(&self, id: &str, chunk: &str) -> Option<Job> {
        let mut jobs = self.lock_jobs();
        let e = jobs.get_mut(id)?;
        e.append(chunk);
        Some(e.job.clone())
    }

    /// `chunk` of job `id`'s output, kept, then heard. A durable run's job
    /// says where in its output file the chunk ends (`file_end`).
    pub(super) fn heard(&self, id: &str, chunk: &str, file_end: Option<u64>) {
        let job = {
            let mut jobs = self.lock_jobs();
            let Some(e) = jobs.get_mut(id) else {
                return;
            };
            e.append(chunk);
            if let (Some(d), Some(end)) = (e.detached.as_mut(), file_end) {
                d.file_end = end;
            }
            e.job.clone()
        };
        self.events().on_output(&job, JobOutput::Chunk(chunk));
    }

    /// `n` bytes of job `id`'s output went by unheard: its watch skipped to
    /// what the buffer can hold, and the buffer's end now stands for
    /// `file_end` of its file. The buffer starts over, and the model is
    /// told how much it missed.
    pub(super) fn skipped(&self, id: &str, n: usize, file_end: u64) {
        if let Some(e) = self.lock_jobs().get_mut(id) {
            e.skip(n);
            if let Some(d) = e.detached.as_mut() {
                d.file_end = file_end;
            }
        }
    }

    /// Hand the listener in place the running set put last, unless another
    /// caller is handing it over: then that one hands this one's over too.
    /// The listener is looked up for each set, so a delivery that began before
    /// [`set_events`](Self::set_events) hands the later sets to the new one.
    pub(super) fn report_running(&self) {
        self.running
            .deliver(|running| self.events().on_change(running));
    }

    /// Mark job `id` ended with `code` (None: its run panicked), then report
    /// it: Done (unless the run panicked), the running set, the end, the
    /// model's notice. Each event goes to the listener in place when it is
    /// made.
    pub(super) fn finish(&self, id: &str, code: Option<i32>) {
        self.end(id, code, JobStatus::Exited);
    }

    /// [`finish`](Self::finish), with `status` for a job still marked
    /// running (a killed one stays killed). Every end but a kill tells the
    /// model.
    pub(super) fn end(&self, id: &str, code: Option<i32>, status: JobStatus) {
        self.end_kept(id, code, status, None);
    }

    /// [`end`](Self::end) for a durable run's job whose end landed: its
    /// files (`leftover`) are kept while the model has output of it to
    /// read, so a later process takes the job on from them; removed now
    /// when it has none. The notice of its end is owed till the model takes
    /// it in. A job let go meanwhile ([`release_all`](super::JobHub::release_all))
    /// keeps its files for the process that takes it on.
    pub(super) fn end_kept(
        &self,
        id: &str,
        code: Option<i32>,
        status: JobStatus,
        leftover: Option<Leftover>,
    ) {
        let (job, owner, gone, owe) = {
            let mut jobs = self.lock_jobs();
            let Some(e) = jobs.get_mut(id) else {
                return;
            };
            e.job.exit_code = Some(code.unwrap_or(EXIT_UNKNOWN));
            if e.job.status == JobStatus::Running {
                e.job.status = status;
            }
            let owe = (leftover.as_ref())
                .and(e.detached.as_ref())
                .map(|d| d.recorder.clone());
            let mut gone = Vec::new();
            let unread = e.has_unread();
            match (e.detached.as_mut(), leftover) {
                (Some(d), Some(l)) if unread => d.leftover = Some(l),
                (_, l) => gone.extend(l),
            }
            let (job, owner) = (e.job.clone(), e.owner.clone());
            gone.extend(jobs.forget_old_finished());
            self.running.put(jobs.running());
            (job, owner, gone, owe)
        };
        gone.into_iter().for_each(Leftover::remove);
        if code.is_some() {
            self.events().on_output(&job, JobOutput::Done);
        }
        self.report_running();
        self.events().on_exit(&job);
        if job.status != JobStatus::Killed {
            let notice = exit_notice(&job);
            let owed = owe.map(|recorder| Owed {
                id: job.id.clone(),
                notice: notice.clone(),
                recorder,
                whole: false,
            });
            self.tell(owner.as_deref(), notice, owed);
        }
    }
}

/// Run `job` until it exits or `stop` fires (the workspace kills it then).
pub(super) async fn run(
    shared: Arc<Shared>,
    workspace: WorkspaceRef,
    job: Job,
    cwd: PathBuf,
    stop: CancellationToken,
) {
    // Each chunk is kept in the job's buffer, then heard.
    let on_output = OutputChunks::from({
        let shared = shared.clone();
        let id = job.id.clone();
        move |chunk: &str| {
            if let Some(job) = shared.append(&id, chunk) {
                shared.events().on_output(&job, JobOutput::Chunk(chunk));
            }
        }
    });
    let opts = ExecOptions::new(cwd, NO_DEADLINE).with_cancel(stop);
    let ran = AssertUnwindSafe(workspace.shell_streaming(&job.command, opts, on_output))
        .catch_unwind()
        .await;
    shared.finish(&job.id, ran.as_ref().ok().map(|r| r.exit_code));
    if let Err(panic) = ran {
        panic::resume_unwind(panic);
    }
}
