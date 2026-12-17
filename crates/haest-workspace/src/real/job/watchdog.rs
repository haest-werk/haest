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
    /// Starts `job`'s watchdog on a thread of its own.
    pub(super) fn start(job: &Job) -> io::Result<Self> {
        let stopped = Arc::new(AtomicBool::new(false));
        let watch = Watch::new(job, stopped.clone());
        thread::Builder::new()
            .name("haest-job-watchdog".into())
            .stack_size(STACK)
            .spawn(move || watch.run())?;
        Ok(Self { stopped })
    }

    /// No cut begins from now on, and a cut under way adds no count byte.
    /// Called holding the cut lock, so no cut is under way unless one held
    /// the lock past the end's tries.
    pub(super) fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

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
    /// A cut whose last count byte found no room: the lock stays held
    /// until a look adds it.
    open: bool,
}

impl Watch {
    fn new(job: &Job, stopped: Arc<AtomicBool>) -> Self {
        Self {
            job: job.clone(),
            lock: job.lock(),
            note: note(job.cap),
            stopped,
            lease: Lease::new(job.lease_looks),
            open: false,
        }
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    fn run(mut self) {
        loop {
            thread::sleep(LOOK);
            if self.stopped() {
                return;
            }
            if self.look() {
                end::expire(&self.job);
            }
        }
    }

    /// One look: whether the lease ran out. Else it adds the count byte a
    /// cut still owes, or cuts the file once it is past its cap.
    fn look(&mut self) -> bool {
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
        let size = fs::metadata(&self.job.output).map_or(0, |m| m.len());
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
        // The end took the lock and let it go meanwhile: the job is over.
        if self.stopped() || !mark(&self.job.cuts) {
            return Cut::None;
        }
        cut_file(&self.job.output, &self.note);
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

/// What a cut left.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Cut {
    /// None began: its first count byte found no room.
    None,
    /// It is over; the lock is let go.
    Done,
    /// The file is cut, but its last count byte found no room: the lock
    /// stays held, and the byte is added at the next look.
    Open,
}

/// The file at `path` cut back to `note`: the note written over its start,
/// then the file cut down to it. What the job appends meanwhile lands after
/// the note or goes with what came before it, never ahead of it. Errors
/// leave the file as they find it: the next look tries again.
pub(super) fn cut_file(path: &Path, note: &[u8]) {
    if let Some(file) = note_over_start(path, note) {
        cut_to_note(&file, note);
    }
}

/// The cut's first step: `note` written over the start of the file at
/// `path`; the file, if it was.
pub(super) fn note_over_start(path: &Path, note: &[u8]) -> Option<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
        .ok()?;
    file.write_all_at(note, 0).ok()?;
    Some(file)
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
