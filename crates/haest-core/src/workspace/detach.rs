//! EXPERIMENTAL: background jobs that outlive the process ([`Detach`]), for
//! durable runs ([`crate::run`]).

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// EXPERIMENTAL: which process a detached job is, as the OS tells it: its
/// id, and when it started. A process with the same id and another start
/// is another process (the id was reused), and is never signalled.
///
/// Built by [`Detach::start`], kept in the job's durable record, and handed
/// back to [`Detach::state`] and [`Detach::kill`] by a later process.
///
/// ```
/// use haest_core::workspace::DetachedProcess;
///
/// let job = DetachedProcess::new(4242, "1764580000.123456");
/// assert_eq!((job.pid, job.started.as_str()), (4242, "1764580000.123456"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DetachedProcess {
    /// The job's shell: it leads the job's own process group.
    pub pid: u32,
    /// When it started, as the OS keeps it, in a form of the [`Detach`]'s
    /// own: compared, never read.
    pub started: String,
}

impl DetachedProcess {
    /// The process `pid`, which started at `started`.
    pub fn new(pid: u32, started: impl Into<String>) -> Self {
        Self {
            pid,
            started: started.into(),
        }
    }
}

/// EXPERIMENTAL: where one detached job keeps what a later process needs, in
/// a dir of its own: what it prints ([`output`](Self::output)), how it ended
/// ([`exit`](Self::exit)) and its lease ([`lease`](Self::lease)).
///
/// ```
/// use std::path::Path;
///
/// use haest_core::workspace::JobFiles;
///
/// let files = JobFiles::new("/data/sessions/s1.d/jobs/3f");
/// assert_eq!(files.output(), Path::new("/data/sessions/s1.d/jobs/3f/output"));
/// assert_eq!(files.exit(), Path::new("/data/sessions/s1.d/jobs/3f/exit"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobFiles {
    dir: PathBuf,
}

impl JobFiles {
    /// The files of the job kept in `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The job's dir.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// What it prints, stdout and stderr together, as it prints it.
    pub fn output(&self) -> PathBuf {
        self.dir.join("output")
    }

    /// How it ended, once it has: its exit code, `killed` (haest stopped
    /// it) or `expired` (its lease ran out).
    pub fn exit(&self) -> PathBuf {
        self.dir.join("exit")
    }

    /// Renewed while a process holds the job ([`Detach::hold`]): one that
    /// nothing renews for the lease is killed by the job itself.
    pub fn lease(&self) -> PathBuf {
        self.dir.join("lease")
    }
}

/// EXPERIMENTAL: how a detached job stands ([`Detach::state`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DetachedState {
    /// Its process is still the one that started it, and runs.
    Running,
    /// It ended on its own with this exit code.
    Exited(i32),
    /// haest killed it ([`Detach::kill`]).
    Killed,
    /// Nothing renewed its lease for the lease's time: it killed itself.
    Expired,
    /// Its process is gone and it left no word of how it ended (killed from
    /// outside, or the machine went down): how it ended is not known.
    Unknown,
}

/// EXPERIMENTAL: how far a workspace has got cutting a detached job's
/// output file back past its cap ([`Detach::cuts`]).
///
/// ```
/// use haest_core::workspace::Cuts;
///
/// // What a workspace that never cuts its jobs' files says.
/// let never = Cuts::Settled(0);
/// assert_ne!(never, Cuts::UnderWay);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Cuts {
    /// None is under way, and this many are done. An offset a reader took
    /// at another count is into another file.
    Settled(u64),
    /// One is under way: its bytes are still moving, so nothing read now
    /// is the file as it will stand. Look again in a moment.
    UnderWay,
}

/// EXPERIMENTAL PLUG POINT: start a background job that outlives this
/// process, and find it again from another one. A workspace with real
/// processes offers one ([`Workspace::detach`](super::Workspace::detach));
/// haest-tools' job hub uses it for a durable run's jobs.
///
/// A detached job's output goes to a file ([`JobFiles::output`]), not a
/// pipe, so it runs on when the process that started it dies; it writes how
/// it ended to [`JobFiles::exit`] as it ends; and it kills itself once no
/// process renewed its lease ([`hold`](Self::hold)) for the lease given at
/// its start, so a job whose conversation is never resumed is not left
/// running for good.
#[async_trait]
pub trait Detach: Send + Sync {
    /// Start `command` in `cwd`, detached, in its own process group, its
    /// files under `files` (the dir is made; a relative one is taken from
    /// this process's current dir, so the job finds it from its own `cwd`);
    /// it kills itself once nothing renewed its lease for `lease`. Returns
    /// which process it is.
    ///
    /// # Errors
    ///
    /// The OS's, making the dir or starting the process.
    async fn start(
        &self,
        command: &str,
        cwd: &Path,
        files: &JobFiles,
        lease: Duration,
    ) -> io::Result<DetachedProcess>;

    /// How the job stands: what its exit file says, else whether
    /// `process` is still the one that started it.
    async fn state(&self, process: &DetachedProcess, files: &JobFiles) -> DetachedState;

    /// Kill the job's process group, only while `process` is still the one
    /// that started it, and say so in its exit file (`killed`). False when
    /// it was not running.
    async fn kill(&self, process: &DetachedProcess, files: &JobFiles) -> bool;

    /// Up to `max` bytes of what it printed, from byte `from` on; empty
    /// when there is no more yet.
    ///
    /// # Errors
    ///
    /// The OS's, reading the file.
    async fn read(&self, files: &JobFiles, from: u64, max: usize) -> io::Result<Vec<u8>>;

    /// How many bytes its output file holds: 0 before the file is there. A
    /// workspace may cut the file back once it grows past a cap (the real
    /// one does, and starts it with a line that says so), and its offsets
    /// start over: [`cuts`](Self::cuts) says when.
    ///
    /// # Errors
    ///
    /// The OS's, looking at the file.
    async fn size(&self, files: &JobFiles) -> io::Result<u64>;

    /// How many times the workspace has cut the output file back past its
    /// cap ([`size`](Self::size)). A reader keeps the count beside its
    /// offset: the file is cut in place, and may grow past that offset again
    /// before the reader looks, so a count that moved is how it knows the
    /// offset no longer points into the same bytes, and reads from the start
    /// again.
    ///
    /// [`Cuts::UnderWay`] while a cut moves the file's bytes. Once the job's
    /// end is written ([`JobFiles::exit`]) the answer is settled and no
    /// longer moves: a cut a kill broke off counts as not done. Only the
    /// workspace's own cuts count, never [`cut`](Self::cut)'s. The default,
    /// for a workspace that never cuts the file, is `Settled(0)`.
    ///
    /// # Errors
    ///
    /// The OS's, looking at the count.
    async fn cuts(&self, files: &JobFiles) -> io::Result<Cuts> {
        let _ = files;
        Ok(Cuts::Settled(0))
    }

    /// Renew its lease: a process holds it.
    ///
    /// # Errors
    ///
    /// The OS's, writing the lease.
    async fn hold(&self, files: &JobFiles) -> io::Result<()>;

    /// Remove its files, once it has ended and that is kept elsewhere: no
    /// later process needs them. Files already gone are no error.
    ///
    /// # Errors
    ///
    /// The OS's, removing them.
    async fn remove(&self, files: &JobFiles) -> io::Result<()>;

    /// Cut the output file of a job that has ended (nothing writes it any
    /// more) down to its bytes from `from` on, after `head` (a line that
    /// says what went, or nothing): the file then holds `head` and those
    /// bytes, and its offsets start over. All or nothing: a stop part way
    /// leaves the file as it was. Returns its new size. The default cuts
    /// nothing.
    ///
    /// # Errors
    ///
    /// The OS's, reading or writing the file;
    /// [`Unsupported`](io::ErrorKind::Unsupported) from the default.
    async fn cut(&self, files: &JobFiles, from: u64, head: &[u8]) -> io::Result<u64> {
        let _ = (files, from, head);
        Err(io::ErrorKind::Unsupported.into())
    }
}

crate::plug_ref! {
    /// A [`Detach`], shared: what [`Workspace::detach`](super::Workspace::detach) hands out.
    pub struct DetachRef(dyn Detach);
}
