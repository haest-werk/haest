//! A `<NAME>_COMMAND` variable's command as a process: run with `sh -c`,
//! waited for within a timeout, and its output read.

use std::{
    collections::BTreeMap,
    io::Read,
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use crate::key_failure::KeyFailure;

/// How long a key's command may take before it is stopped: long enough for
/// a vault that asks for a touch, short enough not to hang a start.
pub(crate) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// How often a running command is looked at.
const POLL: Duration = Duration::from_millis(10);

/// The longest piece of the command's stderr a reason quotes.
const STDERR_QUOTE: usize = 200;

/// A run that gave no key: why, and the output of what it left running.
pub(crate) struct RunFailure {
    pub(crate) why: KeyFailure,
    /// Set when the run was stopped with its output still open.
    pub(crate) left_running: Option<LeftRunning>,
}

impl RunFailure {
    /// A run stopped while `output` was still open.
    pub(crate) fn stopped(why: KeyFailure, output: mpsc::Receiver<String>) -> Self {
        Self {
            why,
            left_running: Some(LeftRunning(output)),
        }
    }
}

impl From<KeyFailure> for RunFailure {
    fn from(why: KeyFailure) -> Self {
        Self {
            why,
            left_running: None,
        }
    }
}

/// The output of what a stopped run left running: `sh` alone is stopped,
/// and the rest of a pipeline (a vault that hangs) may hold it open.
pub(crate) struct LeftRunning(mpsc::Receiver<String>);

impl LeftRunning {
    /// Whether the last of it has ended, closing the output. What it
    /// printed is dropped unread: it may be a key.
    pub(crate) fn ended(&self) -> bool {
        !matches!(self.0.try_recv(), Err(mpsc::TryRecvError::Empty))
    }
}

/// Runs `command` with `sh -c` in `env` alone and answers what it printed
/// (`key_answer` reads it), or why it gave nothing. A reason quotes the
/// command's stderr, never its stdout: that may be a key.
pub(crate) fn run(
    command: &str,
    env: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<String, RunFailure> {
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg(command)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| KeyFailure::Spawn(e.to_string()))?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let deadline = Instant::now().checked_add(timeout);
    let status = match wait(&mut child, deadline, timeout) {
        Ok(status) => status,
        Err(why) => return Err(RunFailure::stopped(why, stdout)),
    };
    // Something the command left running may hold its output open: wait
    // for that no longer than the command itself had.
    let Ok(out) = stdout.recv_timeout(left(deadline)) else {
        return Err(RunFailure::stopped(KeyFailure::OutputHeld(timeout), stdout));
    };
    if !status.success() {
        let err = stderr.recv_timeout(left(deadline)).unwrap_or_default();
        return Err(KeyFailure::Exit {
            status,
            said: first_line(&err),
        }
        .into());
    }
    Ok(out)
}

/// `child`'s exit, or `sh` stopped once `deadline` (the end of `timeout`)
/// has passed.
fn wait(
    child: &mut Child,
    deadline: Option<Instant>,
    timeout: Duration,
) -> Result<ExitStatus, KeyFailure> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if !left(deadline).is_zero() => thread::sleep(POLL),
            Ok(None) => {
                // `sh` alone is stopped. A process group of the command's own
                // would let all of it be stopped, but would also stop a
                // command that reads the terminal (a passphrase prompt) the
                // moment it tried: a background group may not. The next run
                // waits for the rest instead (`LeftRunning`).
                let _ = child.kill();
                let _ = child.wait();
                return Err(KeyFailure::Timeout(timeout));
            }
            // Not killed: a wait that fails (ECHILD, `sh` reaped by a host
            // that ignores SIGCHLD) leaves its pid free for another process.
            Err(e) => return Err(KeyFailure::Wait(e.to_string())),
        }
    }
}

/// The time left until `deadline`. None, a timeout past what the clock
/// holds, is no deadline.
fn left(deadline: Option<Instant>) -> Duration {
    deadline.map_or(Duration::MAX, |d| {
        d.saturating_duration_since(Instant::now())
    })
}

/// Everything `pipe` gives, read on a thread of its own so a full pipe never
/// stops the command; it arrives once the pipe closes.
fn drain(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut bytes);
        }
        let _ = tx.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    rx
}

/// The first line of `stderr` with something on it, cut to
/// [`STDERR_QUOTE`] characters.
fn first_line(stderr: &str) -> Option<String> {
    let line = stderr.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(line.chars().take(STDERR_QUOTE).collect())
}

#[cfg(test)]
#[path = "key_process_tests.rs"]
mod tests;
