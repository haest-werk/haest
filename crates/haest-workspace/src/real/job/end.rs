//! A job's end: its exit file written, its group killed. Whoever writes the
//! exit file first wins (create-exclusive): the wrapper's code, the
//! watchdog's `expired`, a kill's `killed`.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::mpsc,
    thread,
    time::Duration,
};

use haest_core::__private::signal_group;

use super::{DRAIN, Job, watchdog::Watchdog};

/// How long the end waits between its tries at the cut lock.
const LOCK_WAIT: Duration = Duration::from_millis(50);

/// The command ended with `code`: what it left in its group is asked to
/// stop (TERM), the pipe drains ([`DRAIN`] at most), the cut lock is taken
/// ([`Job::lock_tries`] at most), the watchdog stopped and the lock let go,
/// the end written, and the group killed, this process with it.
pub(super) fn end(
    job: &Job,
    code: i32,
    writer: Option<mpsc::Receiver<()>>,
    watchdog: &Watchdog,
) -> ! {
    signal_group(std::process::id(), libc::SIGTERM);
    if let Some(drained) = writer {
        let _ = drained.recv_timeout(DRAIN);
    }
    let lock = job.lock();
    take_lock(&lock, job.lock_tries);
    watchdog.stop();
    // Let go whether this end took it or a cut past the tries still holds
    // it: once the end is written, no cut counts.
    let _ = fs::remove_dir(&lock);
    write_end(&job.exit, &code.to_string());
    die()
}

/// The lease ran out: `expired` is the job's end, unless one was written
/// first, and the whole group is killed.
pub(super) fn expire(job: &Job) -> ! {
    write_end(&job.exit, "expired");
    die()
}

/// The job cannot be watched: `what` failed with `e`. Its command is not
/// run; the job ends as one bash cannot run (126), saying why in its
/// output.
pub(super) fn refused(job: &Job, what: &str, e: &io::Error) -> ! {
    say(job, what, e);
    write_end(&job.exit, "126");
    die()
}

/// `haest: cannot <what>: <e>` in the job's output, where it can be said.
pub(super) fn say(job: &Job, what: &str, e: &io::Error) {
    if let Ok(mut out) = job.output() {
        let _ = out.write_all(format!("haest: cannot {what}: {e}\n").as_bytes());
    }
}

/// Takes the cut lock: `tries` more tries, [`LOCK_WAIT`] apart, after the
/// first. Past them, goes on without it.
pub(super) fn take_lock(lock: &Path, tries: u32) {
    for _ in 0..tries {
        if fs::create_dir(lock).is_ok() {
            return;
        }
        thread::sleep(LOCK_WAIT);
    }
    let _ = fs::create_dir(lock);
}

/// `text` and a newline as the job's end, unless an end is there already.
pub(super) fn write_end(exit: &Path, text: &str) {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(exit);
    if let Ok(mut file) = file {
        let _ = file.write_all(format!("{text}\n").as_bytes());
    }
}

/// SIGKILL to the job's whole group, this process included.
fn die() -> ! {
    signal_group(std::process::id(), libc::SIGKILL);
    // The kill reached this process as it returned; it is not caught.
    std::process::abort()
}
