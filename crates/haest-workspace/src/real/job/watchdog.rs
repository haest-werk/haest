//! The watchdog: a thread of the wrapper's that looks at the job once a
//! second. It ends the job once its lease stayed the same for the lease's
//! time, and cuts its output file back once it grows past its cap. It
//! never starts a process: a full process table cannot stop it.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{FileExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use super::{Job, STACK, end};

/// How often the watchdog looks.
const LOOK: Duration = Duration::from_secs(1);

/// The most of the lease file a look reads: a renewal is one number.
const LEASE_READ: u64 = 256;

/// The watchdog of a running job: [`stop`](Self::stop) it before the
/// job's end is written.
pub(super) struct Watchdog {
    /// Shared with the watchdog's thread, which reads it at each step.
    stopped: Arc<AtomicBool>,
}

impl Watchdog {
    /// Starts `job`'s watchdog on a thread of its own. A panic on it ends
    /// the job ([`watch_over`]): without it, nothing holds the lease or the
    /// cap.
    pub(super) fn start(job: &Job) -> io::Result<Self> {
        let stopped = Arc::new(AtomicBool::new(false));
        let watch = Watch::new(job, stopped.clone())?;
        thread::Builder::new()
            .name("haest-job-watchdog".into())
            .stack_size(STACK)
            .spawn(move || watch_over(watch))?;
        Ok(Self { stopped })
    }

    /// A watchdog whose thread is a test's own steps.
    #[cfg(test)]
    pub(super) fn of(stopped: Arc<AtomicBool>) -> Self {
        Self { stopped }
    }

    /// No cut begins from now on, and a cut under way adds no count byte.
    /// Called holding the cut lock, so no cut is under way unless one held
    /// the lock past the end's tries.
    pub(super) fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

/// The watchdog thread's body: [`Watch::run`], and, should it panic before
/// the end stopped it, the job's end (the command killed, 128 + 9) with
/// why in its output.
fn watch_over(watch: Watch) {
    let (job, stopped) = (watch.job.clone(), watch.stopped.clone());
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| watch.run()));
    if ran.is_err() && !stopped.load(Ordering::SeqCst) {
        end::note(&job.output, WATCHDOG_FAILED);
        end::end_with(&job.exit, &(128 + libc::SIGKILL).to_string());
    }
}

/// What the output says of a job whose watchdog panicked.
pub(crate) const WATCHDOG_FAILED: &str =
    "the job's watchdog failed, so the job was killed: nothing held its lease or its cap";

/// The line a cut writes over the file's start.
pub(super) fn note(cap: u64) -> Vec<u8> {
    format!(
        "[haest: this job printed more than {cap} bytes, so what came before this line was cut]\n"
    )
    .into_bytes()
}

/// The watchdog's thread.
struct Watch {
    job: Job,
    lock: PathBuf,
    note: Vec<u8>,
    stopped: Arc<AtomicBool>,
    lease: Lease,
    /// The output file, opened as the watch starts: its size and its cut
    /// are the file the job writes to, even once its name is unlinked or
    /// taken by another.
    out: File,
    /// A cut whose last count byte found no room: the lock stays held
    /// until a look adds it.
    open: bool,
}

impl Watch {
    fn new(job: &Job, stopped: Arc<AtomicBool>) -> io::Result<Self> {
        let out = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&job.output)?;
        Ok(Self {
            job: job.clone(),
            lock: job.lock(),
            note: note(job.cap),
            stopped,
            lease: Lease::new(job.lease_looks),
            out,
            open: false,
        })
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    fn run(mut self) {
        loop {
            thread::sleep(LOOK);
            if self.look() && !self.stopped() {
                end::expire(&self.job);
            }
            if self.stopped() {
                return;
            }
        }
    }

    /// One look: whether the lease ran out. Else it adds the count byte a
    /// cut still owes, or cuts the file once it is past its cap. Once the
    /// end stopped the watch, nothing.
    fn look(&mut self) -> bool {
        #[cfg(test)]
        panic_for_a_test(&self.job);
        if self.stopped() {
            return false;
        }
        if self.lease.look(read_lease(&self.job.lease)) {
            return true;
        }
        if self.open {
            if mark(&self.job.cuts) {
                self.open = false;
                let _ = fs::remove_dir(&self.lock);
            }
            return false;
        }
        let size = self.out.metadata().map_or(0, |m| m.len());
        if size > self.job.cap && fs::create_dir(&self.lock).is_ok() {
            self.open = self.cut() == Cut::Open;
            if !self.open {
                let _ = fs::remove_dir(&self.lock);
            }
        }
        false
    }

    /// One cut, under the lock: see [`Cut`].
    fn cut(&self) -> Cut {
        if !self.begin() {
            return Cut::NotBegun;
        }
        cut_file(&self.out, &self.note);
        self.close()
    }

    /// A cut's first count byte, unless the end has the job (it took the
    /// lock and let it go meanwhile); whether the cut begins.
    fn begin(&self) -> bool {
        !self.stopped() && mark(&self.job.cuts)
    }

    /// A cut's last count byte, once the file is cut.
    fn close(&self) -> Cut {
        if self.stopped() {
            // The end gave up waiting for this cut: it stays counted as
            // not done.
            return Cut::Done;
        }
        if mark(&self.job.cuts) {
            Cut::Done
        } else {
            Cut::Open
        }
    }
}

/// The marker a test's command carries to have its watchdog panic.
#[cfg(test)]
pub(crate) const PANIC_MARK: &str = "haest-test-watchdog-panics";

/// A test's job whose command carries [`PANIC_MARK`]: its watchdog
/// panics, as a bug in it would.
#[cfg(test)]
fn panic_for_a_test(job: &Job) {
    let marked = job.command.to_str().is_some_and(|c| c.contains(PANIC_MARK));
    assert!(!marked, "a test's job asked its watchdog to panic");
}

/// What a cut left.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Cut {
    /// None began: its first count byte found no room, or the end has the
    /// job.
    NotBegun,
    /// It is over; the lock is let go.
    Done,
    /// The file is cut, but its last count byte found no room: the lock
    /// stays held, and the byte is added at the next look.
    Open,
}

/// `file` cut back to `note`: the note written over its start, then the
/// file cut down to it. What the job appends meanwhile lands after the note
/// or goes with what came before it, never ahead of it. Errors leave the
/// file as they find it: the next look tries again.
pub(super) fn cut_file(file: &File, note: &[u8]) {
    if note_over_start(file, note) {
        cut_to_note(file, note);
    }
}

/// The cut's first step: `note` written over the start of `file`; whether
/// it was.
pub(super) fn note_over_start(file: &File, note: &[u8]) -> bool {
    file.write_all_at(note, 0).is_ok()
}

/// The cut's second step: the file down to the note at its start.
pub(super) fn cut_to_note(file: &File, note: &[u8]) {
    let _ = file.set_len(note.len() as u64);
}

/// One byte added to the cut count; whether it landed.
pub(super) fn mark(cuts: &Path) -> bool {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(cuts)
        .and_then(|mut f| f.write_all(b"x"))
        .is_ok()
}

/// The lease file's first line, as the watchdog compares it: empty when it
/// is not there.
fn read_lease(path: &Path) -> String {
    let mut text = String::new();
    if let Ok(file) = File::open(path) {
        let _ = file.take(LEASE_READ).read_to_string(&mut text);
    }
    text.lines().next().unwrap_or_default().trim().to_string()
}

/// The lease, as the watchdog's looks see it.
#[derive(Debug)]
pub(super) struct Lease {
    /// How many looks in a row it may stay the same.
    looks: u64,
    /// What the last look read (nothing, before the first).
    last: String,
    /// How many looks in a row it stayed the same.
    idle: u64,
}

impl Lease {
    pub(super) fn new(looks: u64) -> Self {
        Self {
            looks,
            last: String::new(),
            idle: 0,
        }
    }

    /// One look, which read `now`: whether the lease ran out.
    pub(super) fn look(&mut self, now: String) -> bool {
        if now == self.last {
            self.idle = self.idle.saturating_add(1);
        } else {
            self.last = now;
            self.idle = 0;
        }
        self.idle >= self.looks
    }
}

#[cfg(test)]
mod tests;
