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
    sync::{Arc, Mutex, MutexGuard, atomic::AtomicBool},
    time::{Duration, Instant},
};

use futures::FutureExt;
use haest_core::{
    newest::Newest,
    workspace::{ExecOptions, OutputChunks, WorkspaceRef},
};
use tokio_util::sync::CancellationToken;

use super::{
    DurableJobs, Job, JobEventsRef, JobOutput, JobRecord, JobStatus,
    entry::{Jobs, Leftover, Owed},
    monitor,
    notice::exit_notice,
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
    /// ([`JobHub::set_subagents`](super::JobHub::set_subagents)); None: the inbox.
    pub(super) agents: Mutex<Option<WeakHub>>,
    /// Whether the agents that start jobs can call TaskStop
    /// ([`JobHub::set_task_stop_offered`](super::JobHub::set_task_stop_offered)).
    pub(super) task_stop: AtomicBool,
    /// Whether the host ends the run once nothing is due
    /// ([`JobHub::set_settles_when_idle`](super::JobHub::set_settles_when_idle)).
    pub(super) settles_when_idle: AtomicBool,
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
        self.stop(id, JobStatus::Killed)
    }

    /// Stop job `id`, marked `status`: [`JobStatus::Killed`] (its end is
    /// told to nobody) or [`JobStatus::TimedOut`] (it is). False when the
    /// job is unknown or no longer running.
    pub(super) fn stop(&self, id: &str, status: JobStatus) -> bool {
        let mut jobs = self.lock_jobs();
        match jobs.get_mut(id) {
            Some(e) if e.job.status == JobStatus::Running => {
                e.job.status = status;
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
        let (job, owner, last_words, tail, gone, owe) = {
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
            let job = e.job.clone();
            // A Monitor's last line and end, while it still counts as
            // running: it stops once they are told.
            let last_words = e.monitor.as_mut().map(|m| {
                let rest = m.rest(Instant::now());
                (rest, monitor::end_notice(&job, m))
            });
            let owner = e.owner.clone();
            // The unread tail for the exit notice, read now: the forget
            // below can drop this very entry (the oldest ended one) before
            // a later lock would look for it.
            let tail = e.unread();
            gone.extend(jobs.forget_old_finished());
            self.running.put(jobs.running());
            (job, owner, last_words, tail, gone, owe)
        };
        // Due no more once told, however this ends, a host's handler
        // panicking below too: a Monitor or a yielded call left due would
        // hold a `-p` run for good.
        let _said_all = SaidAll(self, id);
        gone.into_iter().for_each(Leftover::remove);
        if code.is_some() {
            self.events().on_output(&job, JobOutput::Done);
        }
        self.report_running();
        self.events().on_exit(&job);
        if job.status != JobStatus::Killed {
            let (notice, whole) = match last_words {
                Some((rest, end)) => {
                    self.tell_heard(&job, rest, owner.as_deref());
                    (end, false)
                }
                None => exit_notice(&job, &tail.0, tail.1),
            };
            let owed = owe.map(|recorder| Owed {
                id: job.id.clone(),
                notice: notice.clone(),
                recorder,
                whole,
            });
            self.deliver(&job.id, owner.as_deref(), notice, owed);
        }
    }

    /// `notice` of job `id`'s end, told to `owner` ([`tell`](Self::tell)),
    /// unless the Bash call that yielded into it (T93) has it: one still
    /// muted is held for `unmute` (the call may yet return the end inline);
    /// one the call settled inline tells nothing, its owing noted told. One
    /// unmuted first, or forgotten, is told as usual. The table lock
    /// decides, exactly once, whenever the call settles: a kill that takes
    /// long to land still ends unheard.
    fn deliver(&self, id: &str, owner: Option<&str>, notice: String, owed: Option<Owed>) {
        let settled = {
            let mut jobs = self.lock_jobs();
            match jobs.get_mut(id) {
                Some(e) if e.settled_inline => true,
                Some(e) if e.muted => {
                    e.pending = Some((notice, owed));
                    return;
                }
                Some(_) | None => false,
            }
        };
        if !settled {
            self.tell(owner, notice, owed);
        } else if let Some(o) = owed {
            let _ = o.recorder.note(&JobRecord::Told);
        }
    }
}

/// Job `id`, due no more when this drops ([`Shared::said_all`]).
struct SaidAll<'a>(&'a Shared, &'a str);

impl Drop for SaidAll<'_> {
    fn drop(&mut self) {
        self.0.said_all(self.1);
    }
}

/// Run `job` until it exits, `stop` fires or `timeout` runs out (the
/// workspace kills it then); only a Monitor and a yielded Bash call have
/// one.
pub(super) async fn run(
    shared: Arc<Shared>,
    workspace: WorkspaceRef,
    job: Job,
    cwd: PathBuf,
    stop: CancellationToken,
    timeout: Option<Duration>,
) {
    let on_output = OutputChunks::from({
        let shared = shared.clone();
        let id = job.id.clone();
        move |chunk: &str| shared.output(&id, chunk)
    });
    let opts = ExecOptions::new(cwd, timeout.unwrap_or(NO_DEADLINE)).with_cancel(stop);
    let ran = AssertUnwindSafe(workspace.shell_streaming(&job.command, opts, on_output))
        .catch_unwind()
        .await;
    if ran.as_ref().is_ok_and(|r| r.timed_out) {
        shared.timed_out(&job.id);
    }
    shared.finish(&job.id, ran.as_ref().ok().map(|r| r.exit_code));
    if let Err(panic) = ran {
        panic::resume_unwind(panic);
    }
}
