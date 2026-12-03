//! A `<NAME>_COMMAND` variable's command, run for the key it prints.

use std::{
    collections::BTreeMap,
    io::Read,
    process::{Command, Stdio},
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

/// Runs `command` with `sh -c` in `env` alone and answers what it printed
/// (`key_answer` reads it), or why it gave nothing. A reason quotes the
/// command's stderr, never its stdout: that may be a key.
pub(crate) fn run(
    command: &str,
    env: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<String, KeyFailure> {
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
    // None: a timeout past what the clock holds, which is no deadline.
    let deadline = Instant::now().checked_add(timeout);
    let left = || {
        deadline.map_or(Duration::MAX, |d| {
            d.saturating_duration_since(Instant::now())
        })
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if !left().is_zero() => thread::sleep(POLL),
            Ok(None) => {
                // `sh` alone is stopped. A process group of the command's own
                // would let all of it be stopped, but would also stop a
                // command that reads the terminal (a passphrase prompt) the
                // moment it tried: a background group may not.
                let _ = child.kill();
                let _ = child.wait();
                return Err(KeyFailure::Timeout(timeout));
            }
            Err(e) => return Err(KeyFailure::Wait(e.to_string())),
        }
    };
    // Something the command left running may hold its output open: wait
    // for that no longer than the command itself had.
    let out = stdout
        .recv_timeout(left())
        .map_err(|_still_open| KeyFailure::OutputHeld(timeout))?;
    if !status.success() {
        let err = stderr.recv_timeout(left()).unwrap_or_default();
        return Err(KeyFailure::Exit {
            status,
            said: first_line(&err),
        });
    }
    Ok(out)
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
