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

use super::{DRAIN, Job, args::open_output, watchdog::Watchdog};

/// How long the end waits between its tries at the cut lock.
const LOCK_WAIT: Duration = Duration::from_millis(50);

/// The command ended with `code`: what it left in its group is asked to
/// stop (TERM), the pipe drains ([`DRAIN`] at most), the end is written
/// ([`finish`]) and the group killed, this process with it.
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
    finish(job, &code.to_string(), watchdog, || {
        thread::sleep(LOCK_WAIT)
    });
    die()
}

/// The end's steps of the cut protocol, then the end: the cut lock taken
/// (a cut under way is waited for, [`Job::lock_tries`] more tries at most,
/// `wait` before each), the watchdog stopped, the lock let go, `text`
/// written as the job's end. Once it returns no cut is under way (but one
/// that held the lock past the tries), none begins, and none adds a count
/// byte. Whether it took the lock.
pub(super) fn finish(job: &Job, text: &str, watchdog: &Watchdog, wait: impl FnMut()) -> bool {
    let lock = job.lock();
    let took = take_lock(&lock, job.lock_tries, wait);
    watchdog.stop();
    // Let go whether this end took it or a cut past the tries still holds
    // it: once the end is written, no cut counts.
    let _ = fs::remove_dir(&lock);
    write_end(&job.exit, text);
    took
}

/// The lease ran out: `expired` is the job's end, unless one was written
/// first, and the whole group is killed.
pub(super) fn expire(job: &Job) -> ! {
    end_with(&job.exit, "expired")
}

/// The job cannot be watched: `what` failed with `e`. Its command is not
/// run; the job ends as one bash cannot run (126), saying why in its
/// output.
pub(super) fn refused(job: &Job, what: &str, e: &io::Error) -> ! {
    say(job, what, e);
    end_with(&job.exit, "126")
}

/// `text` as the job's end, unless one is there, and the group killed.
pub(super) fn end_with(exit: &Path, text: &str) -> ! {
    write_end(exit, text);
    die()
}

/// `haest: cannot <what>: <e>` in the job's output, where it can be said.
pub(super) fn say(job: &Job, what: &str, e: &io::Error) {
    note(&job.output, &format!("cannot {what}: {e}"));
}

/// `haest: <text>` as a line of the output file at `output`, where it can
/// be written.
pub(super) fn note(output: &Path, text: &str) {
    if let Ok(mut out) = open_output(output) {
        let _ = out.write_all(format!("haest: {text}\n").as_bytes());
    }
}

/// Takes the cut lock: `tries` more tries after the first, `wait` before
/// each. Past them, goes on without it. Whether it took it.
pub(super) fn take_lock(lock: &Path, tries: u32, mut wait: impl FnMut()) -> bool {
    for _ in 0..tries {
        if fs::create_dir(lock).is_ok() {
            return true;
        }
        wait();
    }
    fs::create_dir(lock).is_ok()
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

/// SIGKILL to the job's whole group, this process included. A member
/// forking at that moment can escape it on macOS: this process gets no
/// repeat rounds (`signal_group`'s doc).
fn die() -> ! {
    signal_group(std::process::id(), libc::SIGKILL);
    // The kill reached this process as it returned; it is not caught.
    std::process::abort()
}
