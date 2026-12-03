//! A `<NAME>_COMMAND` variable's command, run for the key it prints.

use std::{
    collections::BTreeMap,
    io::Read,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

/// How long a key's command may take before it is stopped: long enough for
/// a vault that asks for a touch, short enough not to hang a start.
pub(crate) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// The longest piece of the command's stderr a reason quotes.
const STDERR_QUOTE: usize = 200;

/// Runs `command` with `sh -c` in `env` alone and answers what it printed,
/// trimmed; or why it gave nothing, naming `var` (the `_COMMAND` variable).
/// A reason quotes the command's stderr, never its stdout: that may be a key.
pub(crate) fn run(
    var: &str,
    command: &str,
    env: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<String, String> {
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg(command)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{var}: its command could not start: {e}"))?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{var}: its command did not finish in {timeout:?}"));
            }
            Err(e) => return Err(format!("{var}: waiting for its command failed: {e}")),
        }
    };
    // Something the command left running may hold its output open: wait
    // for that no longer than the command itself had.
    let left = || deadline.saturating_duration_since(Instant::now());
    let out = stdout
        .recv_timeout(left())
        .map_err(|e| format!("{var}: its command's output did not end in {timeout:?} ({e})"))?;
    if !status.success() {
        let err = stderr.recv_timeout(left()).unwrap_or_default();
        return Err(format!(
            "{var}: its command failed ({status}){}",
            quote(&err)
        ));
    }
    let key = out.trim();
    if key.is_empty() {
        return Err(format!("{var}: its command printed nothing"));
    }
    Ok(key.to_string())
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

/// `: <stderr's first line>`, cut to [`STDERR_QUOTE`] characters; nothing
/// when the command said nothing there.
fn quote(stderr: &str) -> String {
    match stderr.lines().map(str::trim).find(|l| !l.is_empty()) {
        Some(line) => format!(": {}", line.chars().take(STDERR_QUOTE).collect::<String>()),
        None => String::new(),
    }
}
