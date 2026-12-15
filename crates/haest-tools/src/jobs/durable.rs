//! EXPERIMENTAL: a durable run's background jobs ([`DurableJobs`]).
//!
//! With durable files set ([`JobHub::set_durable`]) and a call that runs in
//! a durable run, Bash starts its job detached through the workspace
//! ([`Workspace::detach`](haest_core::workspace::Workspace::detach)): the
//! output goes to a file, not a pipe, so the job runs on when haest dies,
//! and the call's [`Recorder`] keeps what a later process needs to find it
//! again: which job it is and the process that runs it (the `starting` and
//! `started` records, written before the model hears it started), how far
//! the model read, and how it ended. [`JobHub::adopt`] reads them back.
//!
//! The hub watches a detached job by polling its file and its process; it
//! renews the job's lease meanwhile, so a job nothing holds kills itself
//! once the lease runs out ([`JOB_LEASE`]).

use std::{
    path::{Path, PathBuf},
    sync::{Arc, PoisonError},
    time::{Duration, Instant},
};

use haest_core::{
    error::report,
    now_ms,
    run::{EffectKey, Recorder, RunKey, RunStoreRef, ToolRecord},
    tool::{ToolContext, ToolError},
    workspace::{DetachRef, DetachedProcess, DetachedState, JobFiles, WorkspaceRef},
};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use self::{
    unread::{Unread, kept},
    watch::{Watch, follow},
};
use super::{
    Job, JobError, JobHub, JobStatus, MAX_JOBS, NewJob,
    entry::{AdoptedEntry, Detached, Leftover, Owed},
    task::Shared,
};

mod unread;
mod watch;

/// How long a durable run's job runs on with no process holding it: one
/// hour. A job whose conversation is not resumed by then kills itself.
pub const JOB_LEASE: Duration = Duration::from_secs(60 * 60);
/// How often a watched job's file and process are looked at.
const POLL: Duration = Duration::from_millis(100);
/// How much of the output the model is shown of a job that ended while no
/// process held it, at most (bytes).
const TAIL: usize = 2_000;
/// The exit code a killed job reports, as a killed job on pipes does.
const KILLED: i32 = 128 + 9;
/// The exit code of a job whose end is not known.
const UNKNOWN: i32 = -1;

/// EXPERIMENTAL: where a durable run's jobs keep their files, and how long
/// one runs on with nothing holding it ([`JobHub::set_durable`]).
///
/// ```
/// use std::time::Duration;
///
/// use haest_tools::{DurableJobs, JOB_LEASE};
///
/// let jobs = DurableJobs::new("/data/sessions/s1.d/jobs");
/// assert_eq!(jobs.lease(), JOB_LEASE);
/// let short = jobs.with_lease(Duration::from_secs(60));
/// assert_eq!(short.lease(), Duration::from_secs(60));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DurableJobs {
    dir: PathBuf,
    lease: Duration,
}

impl DurableJobs {
    /// Each job's files in a dir of its own under `dir`, named by its Bash
    /// call's effect key; a lease of [`JOB_LEASE`]. A relative `dir` is
    /// taken from the current dir now, so the records name the same files
    /// for a later process that runs elsewhere.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        Self {
            dir: std::path::absolute(&dir).unwrap_or(dir),
            lease: JOB_LEASE,
        }
    }

    /// The same, with another lease (one second at least).
    #[must_use]
    pub fn with_lease(mut self, lease: Duration) -> Self {
        self.lease = lease.max(Duration::from_secs(1));
        self
    }

    /// Where the jobs' dirs go.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// How long a job runs on with nothing holding it.
    pub fn lease(&self) -> Duration {
        self.lease
    }
}

/// Which job a Bash call starts: its first record, before it starts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct JobStart {
    pub(crate) id: String,
    pub(crate) command: String,
    pub(crate) description: String,
    pub(crate) files: JobFiles,
    /// The run the call is of: a later process records on its behalf.
    pub(crate) run: RunKey,
    /// A yielded Bash call's timeout, in ms (T168): the job is killed once
    /// it has run this long, by whichever process holds it then, and the
    /// model awaits its end. None (an older haest's record too): a job
    /// started with `run_in_background`, which runs until it ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) timeout_ms: Option<u64>,
}

impl JobStart {
    /// When the job is to be killed, for one that started at `started`:
    /// None for one with no timeout, or one so far off an [`Instant`]
    /// cannot hold it (never).
    fn deadline(&self, started: Instant) -> Option<Instant> {
        started.checked_add(Duration::from_millis(self.timeout_ms?))
    }
}

/// What a Bash call that started a durable run's job records, in order.
///
/// A record of a kind a newer haest adds does not read as one, and is
/// skipped as another tool's record is ([`found_jobs`]): the job is taken
/// on from its other records and its process, as ever. That is the safe
/// side here, as it is for an Agent member's record, the reverse of Code's:
/// failing closed would leave a job that still runs with nothing holding
/// it, so its lease would end it, and its end would never be told. A
/// skipped record cannot make a job look ended (an `ended` record with an
/// end a newer haest adds reads as [`JobEnd::Lost`]), nor hide its end.
/// The one cost: were the new kind to say the model took the end's notice
/// in, the model is told of that end again, which says nothing false.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "job", rename_all = "snake_case")]
pub(crate) enum JobRecord {
    /// About to start it.
    Starting(JobStart),
    /// It runs as this process.
    Started { process: DetachedProcess },
    /// The model has read its output up to `upto` of its file, as the file
    /// stood after the workspace's `cuts`th cut of it
    /// ([`Detach::cuts`](haest_core::workspace::Detach::cuts)): an offset
    /// of another count is into another file. An older haest's record has
    /// no count, and reads as 0.
    Read {
        upto: u64,
        #[serde(default)]
        cuts: u64,
    },
    /// It ended, and the model was told (or it never started).
    Ended { end: JobEnd },
    /// The model took in the notice of its end.
    Told,
}

/// How a durable run's job ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "how", rename_all = "snake_case")]
pub(crate) enum JobEnd {
    Exited {
        code: i32,
    },
    Killed,
    /// Killed when its call's timeout ran out (T168): told, as an exit is.
    TimedOut,
    Expired,
    NotStarted,
    /// Ended, how not known here. An end a newer haest added reads as this
    /// (RS-INT-11), so its `ended` record still ends the job, and the model
    /// is not told of it again.
    #[serde(other)]
    Lost,
}

impl JobEnd {
    /// How a job that is not running stands, as an end.
    fn of(state: DetachedState) -> Self {
        match state {
            DetachedState::Exited(code) => Self::Exited { code },
            DetachedState::Killed => Self::Killed,
            DetachedState::Expired => Self::Expired,
            _ => Self::Lost,
        }
    }

    /// Its status and exit code, as the job reads them.
    fn status(self) -> (JobStatus, i32) {
        match self {
            Self::Exited { code } => (JobStatus::Exited, code),
            Self::Killed => (JobStatus::Killed, KILLED),
            Self::TimedOut => (JobStatus::TimedOut, KILLED),
            Self::Expired => (JobStatus::Expired, KILLED),
            Self::Lost | Self::NotStarted => (JobStatus::Lost, UNKNOWN),
        }
    }
}

/// What [`JobHub::launch`] needs to start a job detached.
struct Launch {
    detach: DetachRef,
    files: JobFiles,
    lease: Duration,
    run: RunKey,
    recorder: Recorder,
}

/// EXPERIMENTAL: what [`JobHub::adopt`] found of the jobs another process
/// started.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Adopted {
    /// Still running: watched again, as if this hub had started them.
    pub running: Vec<Job>,
    /// Ended while no process held them, or how they ended is not known:
    /// the model is told, with the end of what they printed.
    pub ended: Vec<Job>,
    /// Ended before the stop, and the model had not taken in the notice of
    /// it (haest stopped first): the model is told again, with the end of
    /// what they printed that it had not read.
    pub told_again: Vec<Job>,
}

impl JobHub {
    /// EXPERIMENTAL: a durable run's jobs keep their files under
    /// `durable`'s dir from now on (None: no job is started detached). A
    /// Bash call in a durable run then starts its job detached, when the
    /// workspace can ([`Workspace::detach`](haest_core::workspace::Workspace::detach)):
    /// it survives this process, and [`adopt`](Self::adopt) finds it again
    /// from the run's records. A call outside a durable run starts one on
    /// pipes, as ever.
    pub fn set_durable(&self, durable: Option<DurableJobs>) {
        *self.shared().durable() = durable;
    }

    /// How a job of `ctx`'s call starts detached; None when it starts on
    /// pipes.
    fn launching(&self, ctx: &ToolContext) -> Option<Launch> {
        let durable = self.shared().durable().clone()?;
        let recorder = ctx.recorder();
        let key: EffectKey = ctx.effect_key()?;
        if !recorder.is_on() {
            return None;
        }
        Some(Launch {
            detach: ctx.workspace().detach()?,
            files: JobFiles::new(durable.dir.join(key.as_str())),
            lease: durable.lease,
            run: ctx.run_key()?.clone(),
            recorder,
        })
    }

    /// Start `job` for a Bash call: detached when the call runs in a
    /// durable run and the hub has durable files ([`set_durable`](Self::set_durable)),
    /// else as [`start`](Self::start) does. A detached job is recorded
    /// before it starts and once it runs, before this returns: a call whose
    /// records do not land starts nothing (one that started is killed).
    pub(crate) async fn launch(&self, job: NewJob, ctx: &ToolContext) -> Result<Job, ToolError> {
        let Some(how) = self.launching(ctx) else {
            return self
                .start(job, ctx)
                .map_err(|e: JobError| ToolError::Failed(e.to_string()));
        };
        let (command, description, muted, timeout) = job.into_parts();
        let shared = self.shared();
        let stop = CancellationToken::new();
        let release = CancellationToken::new();
        let job = {
            let mut jobs = shared.lock_jobs();
            if jobs.running().len() >= MAX_JOBS {
                let e = JobError::TooMany { max: MAX_JOBS };
                return Err(ToolError::Failed(e.to_string()));
            }
            let owner = ctx.subagent().map(String::from);
            let job = jobs.add(
                command.clone(),
                description.clone(),
                stop.clone(),
                owner,
                None,
                muted,
            );
            if let Some(e) = jobs.get_mut(&job.id) {
                e.run = Some(how.run.clone());
                e.detached = Some(Detached {
                    recorder: how.recorder.clone(),
                    file_end: 0,
                    read_to: 0,
                    cuts: 0,
                    release: release.clone(),
                    leftover: None,
                });
            }
            job
        };
        // Until it is watched, a start that stops (an error, or this future
        // dropped) takes the job back out, and kills it if it started.
        let mut starting = Starting {
            shared: shared.clone(),
            id: job.id.clone(),
            process: None,
            watched: false,
        };
        let start = JobStart {
            id: job.id.clone(),
            command: command.clone(),
            description,
            files: how.files.clone(),
            run: how.run.clone(),
            timeout_ms: timeout.map(|t| u64::try_from(t.as_millis()).unwrap_or(u64::MAX)),
        };
        let deadline = start.deadline(job.started);
        if let Err(e) = how.recorder.record(&JobRecord::Starting(start)).await {
            return Err(ToolError::Failed(format!(
                "The job was not started: its record could not be saved ({}).",
                report(&e)
            )));
        }
        let process = match how
            .detach
            .start(&command, ctx.cwd(), &how.files, how.lease)
            .await
        {
            Ok(process) => process,
            Err(e) => {
                let end = JobRecord::Ended {
                    end: JobEnd::NotStarted,
                };
                let _ = how.recorder.record(&end).await;
                return Err(ToolError::Failed(format!("The job did not start: {e}.")));
            }
        };
        starting.process = Some((how.detach.clone(), process.clone(), how.files.clone()));
        let started = JobRecord::Started {
            process: process.clone(),
        };
        if let Err(e) = how.recorder.record(&started).await {
            starting.process = None;
            how.detach.kill(&process, &how.files).await;
            return Err(ToolError::Failed(format!(
                "The job was stopped: its record could not be saved ({}).",
                report(&e)
            )));
        }
        starting.watched = true;
        let watch = Watch {
            shared: shared.clone(),
            id: job.id.clone(),
            detach: how.detach,
            process,
            files: how.files,
            recorder: how.recorder,
            lease: how.lease,
            offset: 0,
            cuts: 0,
            pending: Vec::new(),
            deadline,
            _live: shared.live.clone(),
        };
        tokio::spawn(follow(watch, stop, release));
        shared.running.put(shared.running());
        shared.report_running();
        Ok(job)
    }

    /// EXPERIMENTAL: take on the durable run's jobs another process started
    /// (it died, or was stopped), from what their Bash calls recorded:
    /// `records`, every tool record of the conversation's runs in the order
    /// written (others are skipped), kept in `store`. Each job keeps its id;
    /// later ones follow.
    ///
    /// - One still running (the same process, by its start time: a pid the
    ///   system gave another process since is never taken for it) is
    ///   watched again: its end reaches the model through the inbox, with
    ///   the end of what it printed since the model last took a notice in;
    ///   TaskStop kills its group.
    /// - One that ended while no process held it is reported to the model,
    ///   with how it ended and the end of what it printed that the model has
    ///   not read.
    /// - One whose end is not known (its process is gone and it left no
    ///   exit code, or haest stopped while starting it) is reported as such,
    ///   never guessed.
    /// - One whose end was recorded is taken on as ended, with what it
    ///   printed that the model has not read, for the notice that re-tells
    ///   it. The model is
    ///   told of its end again when it never took the notice in (haest
    ///   stopped first: [`taken_in`](Self::taken_in)); a job a hub killed,
    ///   or one that never started, has nothing to tell. One read whole and
    ///   told is left.
    ///
    /// A job reported ended is recorded so, and noted told once the model
    /// takes the notice in. An ended job's files go once the model has
    /// read all it printed (or the job is forgotten,
    /// [`MAX_FINISHED`](super::MAX_FINISHED)), so a stop before that leaves
    /// them for the next process, cut down to what it has not read; one
    /// whose start was cut off keeps them: it may run yet. Nothing is
    /// adopted without `workspace`'s
    /// [`detach`](haest_core::workspace::Workspace::detach).
    pub async fn adopt(
        &self,
        records: &[ToolRecord],
        workspace: &WorkspaceRef,
        store: &RunStoreRef,
    ) -> Adopted {
        let mut adopted = Adopted::default();
        let Some(detach) = workspace.detach() else {
            return adopted;
        };
        let shared = self.shared();
        let lease = (shared.durable().as_ref()).map_or(JOB_LEASE, DurableJobs::lease);
        for found in found_jobs(records) {
            let Some(start) = found.start else {
                continue;
            };
            shared.lock_jobs().see_id(&start.id);
            let recorder = Recorder::for_call(store, &start.run, &found.call_id);
            // How it stands, before its file is read: what a job that is
            // over printed is all there, and a running one's watch reads on
            // from where this read stops.
            let state = match (&found.ended, &found.process) {
                (None, Some(process)) => detach.state(process, &start.files).await,
                _ => DetachedState::Unknown,
            };
            let running = state == DetachedState::Running;
            let mut unread =
                Unread::load(&detach, &start.files, found.upto, found.cuts, running).await;
            let mut job = Job {
                id: start.id.clone(),
                command: start.command.clone(),
                description: start.description.clone(),
                status: JobStatus::Running,
                exit_code: None,
                started: since(found.t),
            };
            if let Some(end) = found.ended {
                // Its end is recorded. The model is told it again when it
                // never took the notice in; a job a hub killed (the model,
                // or the end of its turn) or one never started has nothing
                // to tell. Output it has not read stays in its files till
                // it is read or the notice that holds all of it is taken
                // in; a job told and read whole is left, its files removed
                // if a stop came before they were.
                let tell = !found.told && !matches!(end, JobEnd::Killed | JobEnd::NotStarted);
                if end == JobEnd::NotStarted || (!tell && !unread.any()) {
                    let _ = detach.remove(&start.files).await;
                    continue;
                }
                let (status, code) = end.status();
                (job.status, job.exit_code) = (status, Some(code));
                let detached = kept(&detach, &start.files, &recorder, &unread).await;
                let entry = AdoptedEntry {
                    run: start.run.clone(),
                    stop: CancellationToken::new(),
                    detached: Some(detached),
                    awaited: false,
                };
                let (missed, text) = (unread.missed, unread.all());
                let told = tell.then(|| told_again(&job, &text, missed));
                shared.lock_jobs().adopt(job.clone(), text, missed, entry);
                if let Some((notice, whole)) = told {
                    shared.events().on_exit(&job);
                    let owed = Owed {
                        id: job.id.clone(),
                        notice: notice.clone(),
                        recorder,
                        whole,
                    };
                    shared.tell(None, notice, Some(owed));
                    adopted.told_again.push(job);
                }
                continue;
            }
            let cut_off = found.process.is_none();
            if let (true, Some(process)) = (running, found.process) {
                let stop = CancellationToken::new();
                let release = CancellationToken::new();
                let detached = Detached {
                    recorder: recorder.clone(),
                    file_end: unread.offset - unread.pending.len() as u64,
                    read_to: unread.from,
                    cuts: unread.cuts,
                    release: release.clone(),
                    leftover: None,
                };
                // A yielded call's job: still the model's call, bounded by
                // its timeout from when it started, and awaited (T168).
                let deadline = start.deadline(job.started);
                let entry = AdoptedEntry {
                    run: start.run.clone(),
                    stop: stop.clone(),
                    detached: Some(detached),
                    awaited: start.timeout_ms.is_some(),
                };
                let text = std::mem::take(&mut unread.text);
                shared
                    .lock_jobs()
                    .adopt(job.clone(), text, unread.missed, entry);
                let watch = Watch {
                    shared: shared.clone(),
                    id: job.id.clone(),
                    detach: detach.clone(),
                    process,
                    files: start.files.clone(),
                    recorder,
                    lease,
                    offset: unread.offset,
                    cuts: unread.cuts,
                    pending: unread.pending,
                    deadline,
                    _live: shared.live.clone(),
                };
                tokio::spawn(follow(watch, stop, release));
                adopted.running.push(job);
                continue;
            }
            let end = if cut_off {
                JobEnd::Lost
            } else {
                JobEnd::of(state)
            };
            let (status, code) = end.status();
            (job.status, job.exit_code) = (status, Some(code));
            let landed = (recorder.record(&JobRecord::Ended { end }).await).is_ok();
            // Recorded, its files go once the model has read it all: when
            // it takes in the notice that holds all of it, else once
            // take read it (a job cut off keeps them: it may run yet).
            let detached = if landed && !cut_off {
                Some(kept(&detach, &start.files, &recorder, &unread).await)
            } else {
                None
            };
            let (missed, text) = (unread.missed, unread.all());
            let (notice, whole) = while_away(&job, cut_off, &text, missed);
            let entry = AdoptedEntry {
                run: start.run.clone(),
                stop: CancellationToken::new(),
                detached,
                awaited: false,
            };
            shared.lock_jobs().adopt(job.clone(), text, missed, entry);
            shared.events().on_exit(&job);
            let owed = landed.then(|| Owed {
                id: job.id.clone(),
                notice: notice.clone(),
                recorder,
                whole,
            });
            shared.tell(None, notice, owed);
            adopted.ended.push(job);
        }
        let gone = {
            let mut jobs = shared.lock_jobs();
            let gone = jobs.forget_old_finished();
            shared.running.put(jobs.running());
            gone
        };
        gone.into_iter().for_each(Leftover::remove);
        shared.report_running();
        adopted
    }

    /// EXPERIMENTAL: what main took in (a user message's text, as its loop
    /// hands it on: [`LoopEvent::User`](haest_core::LoopEvent::User)). The
    /// end of a durable run's job whose notice it holds is noted told now,
    /// so a resume does not tell it again; until then (a stop before main
    /// read it), a resume tells it again ([`adopt`](Self::adopt)). A
    /// notice that held all the job printed takes its files with it once
    /// the telling landed. A host with durable turns calls it for each of
    /// main's user messages.
    pub fn taken_in(&self, text: &str) {
        let shared = self.shared();
        let done: Vec<Owed> = {
            let mut owed = shared.lock_owed();
            let (done, rest) = std::mem::take(&mut *owed)
                .into_iter()
                .partition(|o| text.contains(&o.notice));
            *owed = rest;
            done
        };
        for o in done {
            let leftover = if o.whole {
                let mut jobs = shared.lock_jobs();
                let d = jobs.get_mut(&o.id).and_then(|e| e.detached.as_mut());
                d.and_then(|d| d.leftover.take())
            } else {
                None
            };
            let rt = tokio::runtime::Handle::try_current();
            match (leftover, rt) {
                // Its files go once the telling landed: a stop before
                // keeps them for the next telling.
                (Some(left), Ok(rt)) => {
                    rt.spawn(async move {
                        if o.recorder.record(&JobRecord::Told).await.is_ok() {
                            let _ = left.detach.remove(&left.files).await;
                        }
                    });
                }
                // Noted, not waited for: one lost to a kill is told again.
                _ => {
                    let _ = o.recorder.note(&JobRecord::Told);
                }
            }
        }
    }

    /// EXPERIMENTAL: how many durable run's jobs a watch of this hub still
    /// follows. A watch holds its job's run's recorder (and so the session
    /// file) until it ends: a job that ended, was killed, or was let go
    /// ([`release_all`](Self::release_all)) ends its watch at its next look.
    /// A host that stops waits for 0 before it lets the session go.
    pub fn watching(&self) -> usize {
        Arc::strong_count(&self.shared().live) - 1
    }

    /// EXPERIMENTAL: let every durable run's job go: its watch ends, it
    /// leaves this hub and runs on, for a later process to
    /// [`adopt`](Self::adopt) (or until its lease runs out). Every other
    /// running job is killed, as [`kill_all`](Self::kill_all) does. Returns
    /// the jobs let go. For a host that stops while its turn is not over
    /// (suspended, waiting).
    pub fn release_all(&self) -> Vec<Job> {
        let shared = self.shared();
        let released: Vec<Job> = {
            let mut jobs = shared.lock_jobs();
            let ids: Vec<String> = jobs
                .running()
                .into_iter()
                .filter(|j| jobs.get(&j.id).is_some_and(|e| e.detached.is_some()))
                .map(|j| j.id)
                .collect();
            let mut released = Vec::new();
            for id in ids {
                if let Some(e) = jobs.remove(&id) {
                    if let Some(d) = &e.detached {
                        d.release.cancel();
                    }
                    released.push(e.job);
                }
            }
            shared.running.put(jobs.running());
            released
        };
        shared.report_running();
        self.kill_all();
        released
    }
}

/// A detached job on its way to being watched ([`JobHub::launch`]). Dropped
/// before it is (a record that did not land, a start that failed, or the
/// call's future dropped part way, a Code program's timeout), it takes the
/// job out of the table and puts the running set again, and kills the job's
/// process if one started: no job the hub lists runs unwatched, none runs
/// that the hub cannot kill.
struct Starting {
    shared: Arc<Shared>,
    id: String,
    process: Option<(DetachRef, DetachedProcess, JobFiles)>,
    watched: bool,
}

impl Drop for Starting {
    fn drop(&mut self) {
        if self.watched {
            return;
        }
        {
            // This runs while a panic unwinds too: a poisoned table is still
            // the table.
            let jobs = &self.shared.jobs;
            let mut jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            jobs.remove(&self.id);
            self.shared.running.put(jobs.running());
        }
        self.shared.report_running();
        let Some((detach, process, files)) = self.process.take() else {
            return;
        };
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                detach.kill(&process, &files).await;
            });
        }
    }
}

/// When a job started `t` (ms since the epoch) began, as an [`Instant`]:
/// now, for a time in the future or past what an Instant reaches.
fn since(t: u64) -> Instant {
    let ago = Duration::from_millis(now_ms().saturating_sub(t));
    Instant::now().checked_sub(ago).unwrap_or_else(Instant::now)
}

/// One Bash call's job, as its records say.
struct Found {
    key: EffectKey,
    call_id: String,
    /// When its first record was written.
    t: u64,
    start: Option<JobStart>,
    process: Option<DetachedProcess>,
    upto: u64,
    /// The workspace's count of cuts `upto` is of.
    cuts: u64,
    /// How it ended, once that was recorded.
    ended: Option<JobEnd>,
    /// The model took in the notice of its end.
    told: bool,
}

/// The jobs `records` tell of, one per call, in the order they started.
fn found_jobs(records: &[ToolRecord]) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    for r in records {
        // Another tool's record, or a kind a newer haest adds: skipped,
        // which `JobRecord`'s doc says is safe.
        let Ok(record) = r.read::<JobRecord>() else {
            continue;
        };
        let at = match found.iter().position(|f| f.key == r.key) {
            Some(at) => at,
            None => {
                found.push(Found {
                    key: r.key.clone(),
                    call_id: r.call_id.clone(),
                    t: r.t,
                    start: None,
                    process: None,
                    upto: 0,
                    cuts: 0,
                    ended: None,
                    told: false,
                });
                found.len() - 1
            }
        };
        let f = &mut found[at];
        match record {
            JobRecord::Starting(start) => f.start = Some(start),
            JobRecord::Started { process } => f.process = Some(process),
            // The last stands: the file may have been cut back since an
            // earlier one (its cap, or its end), and offsets start over.
            JobRecord::Read { upto, cuts } => (f.upto, f.cuts) = (upto, cuts),
            JobRecord::Ended { end } => f.ended = Some(end),
            JobRecord::Told => f.told = true,
        }
    }
    found
}

/// What the model is told of `job`, which ended while no process held it:
/// how (`cut_off`: haest stopped while starting it), and the end of
/// `unread` (`missed` bytes before it the buffer could not hold). Also
/// whether the notice holds all of it.
fn while_away(job: &Job, cut_off: bool, unread: &str, missed: usize) -> (String, bool) {
    let id = &job.id;
    let how = match (cut_off, job.status, job.exit_code) {
        (true, ..) => format!(
            "haest stopped while starting background job {id}, so whether it ran, and how it ended, is not known"
        ),
        (_, JobStatus::Exited, Some(code)) => format!(
            "Background job {id} exited with code {code} while this conversation was not running"
        ),
        (_, JobStatus::Killed, _) => {
            format!("Background job {id} was killed while this conversation was not running")
        }
        (_, JobStatus::Expired, _) => format!(
            "Background job {id} was killed when its lease ran out: no process held it while this conversation was not running"
        ),
        _ => format!(
            "Background job {id} ended while this conversation was not running, and how it ended is not known"
        ),
    };
    told(&how, job, unread, missed)
}

/// What the model is told again of `job`, whose end was recorded before
/// a stop that came before the model took the notice in: how it ended, and
/// the end of `unread`. Also whether the notice holds all of it.
fn told_again(job: &Job, unread: &str, missed: usize) -> (String, bool) {
    let how = format!("Background job {} {}", job.id, job.state());
    told(&how, job, unread, missed)
}

/// The notice of `job`'s end, `how` it ended first, then the end of
/// `unread`; and whether it holds all of it (`missed` bytes before it the
/// buffer could not hold). There is no read-back tool (T94 S5): the tail
/// in the notice is how the model gets a job's output.
pub(super) fn told(how: &str, job: &Job, unread: &str, missed: usize) -> (String, bool) {
    let command = &job.command;
    let tail = match unread.len() {
        0 => "It printed nothing.".to_string(),
        n if n <= TAIL => format!("What it printed:\n{unread}"),
        _ => {
            let mut from = unread.len() - TAIL;
            while !unread.is_char_boundary(from) {
                from += 1;
            }
            format!("The end of what it printed:\n{}", &unread[from..])
        }
    };
    let notice = format!("[{how}: {command}]\n{tail}");
    (notice, missed == 0 && unread.len() <= TAIL)
}

/// How many bytes at the end of `bytes` are a character not yet whole.
fn incomplete_tail(bytes: &[u8]) -> usize {
    let from = bytes.len().saturating_sub(4);
    for i in (from..bytes.len()).rev() {
        let b = bytes[i];
        if b & 0xC0 == 0x80 {
            continue;
        }
        let needs = match b {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1,
        };
        let has = bytes.len() - i;
        return if has < needs { has } else { 0 };
    }
    0
}

/// The whole characters at the front of `bytes`, taken out and decoded
/// (bytes that are no character replaced); a character cut off at the end
/// stays for its next bytes.
fn whole_chars(bytes: &mut Vec<u8>) -> String {
    let cut = bytes.len() - incomplete_tail(bytes);
    let text = String::from_utf8_lossy(&bytes[..cut]).into_owned();
    bytes.drain(..cut);
    text
}

#[cfg(test)]
mod tests;
