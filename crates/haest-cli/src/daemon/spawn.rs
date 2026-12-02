//! Starting a background session: this command line again, as `haest
//! --daemon=<id>`, in a session of its own (no terminal reaches it), and
//! back once its control socket answers.

use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};

use haest::transport::{connect_session, running_sessions};

use super::{log_of, short};
use crate::render::inert;

/// How long a background session gets to answer on its socket: its build
/// starts its MCP servers, each of which may take `mcp_connect` (15 s).
const READY: Duration = Duration::from_secs(60);

/// How often the start looks whether the socket answers.
const POLL: Duration = Duration::from_millis(50);

/// How much of the log a failed start shows.
const TAIL: usize = 20;

/// The stream id of the background session that serves session `resume`
/// (an id, or a prefix only one has), when one already runs here: a
/// resume of it attaches instead of starting it twice.
pub(crate) async fn already_running(control_dir: &Path, resume: &str) -> Option<String> {
    let found = running_sessions(control_dir).await;
    let mut serving = found
        .iter()
        .filter(|r| r.discovery.detached && r.session().starts_with(resume));
    match (serving.next(), serving.next()) {
        (Some(one), None) => Some(one.discovery.sid.clone()),
        _ => None,
    }
}

/// Start this command line's conversation in the background, its log in
/// `data_dir`, its socket in `control_dir`; its stream id once the socket
/// answers. Err: why it did not start, with the end of its log.
pub(crate) async fn start(control_dir: &Path, data_dir: &Path) -> Result<String, String> {
    let sid = uuid::Uuid::new_v4().to_string();
    let log_path = log_of(data_dir, &sid);
    let log = open_log(&log_path)
        .map_err(|e| format!("cannot write the log {}: {e}", log_path.display()))?;
    let exe = std::env::current_exe().map_err(|e| format!("cannot find haest's binary: {e}"))?;
    let out = log
        .try_clone()
        .map_err(|e| format!("cannot write the log {}: {e}", log_path.display()))?;
    let mut cmd = Command::new(exe);
    cmd.arg(format!("--daemon={sid}"))
        .args(own_args(std::env::args_os()))
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(log);
    detach(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start the background session: {e}"))?;
    let ready = ready(control_dir, &sid, &mut child).await;
    // Reaped when it ends, while this process lives on (attached to it).
    std::thread::spawn(move || child.wait());
    ready
        .map(|()| sid)
        .map_err(|why| with_tail(&why, &log_path))
}

/// This run's arguments as the background session takes them: all but
/// the program and `--bg`, which would start it again.
fn own_args(argv: impl Iterator<Item = OsString>) -> Vec<OsString> {
    argv.skip(1).filter(|a| a != "--bg").collect()
}

/// The log, new, readable by its user only, in a dir only its user reaches.
fn open_log(path: &Path) -> std::io::Result<File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// `cmd` starts in a session of its own: no hangup, job control signal or
/// Ctrl+C of this terminal reaches it.
#[expect(
    unsafe_code,
    reason = "setsid(2) between fork and exec, the one way a child leaves its parent's session"
)]
fn detach(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    let new_session = || {
        // SAFETY: setsid takes no arguments and touches no memory; it fails
        // only for a process group leader, which a forked child is not.
        if unsafe { libc::setsid() } == -1 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    };
    // SAFETY: the hook runs in the forked child before exec, where only
    // async-signal-safe calls may run: setsid is one, and the error read
    // after it is errno, the child's own. It allocates nothing.
    unsafe {
        cmd.pre_exec(new_session);
    }
}

/// Waits until `sid`'s socket answers. Err when the process ended first, or
/// [`READY`] passed.
async fn ready(control_dir: &Path, sid: &str, child: &mut Child) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + READY;
    loop {
        if connect_session(control_dir, sid).await.is_ok() {
            return Ok(());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                return Err(format!(
                    "the background session stopped as it started ({status})"
                ));
            }
            Ok(None) => {}
            Err(e) => return Err(format!("cannot tell whether it started: {e}")),
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "the background session did not answer in {} s; it may still be starting (haest ctl logs {})",
                READY.as_secs(),
                short(sid)
            ));
        }
        tokio::time::sleep(POLL).await;
    }
}

/// `why`, then the last lines of the log, where the background session said
/// why it stopped.
fn with_tail(why: &str, log: &Path) -> String {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    let tail = lines[lines.len().saturating_sub(TAIL)..].join("\n");
    if tail.trim().is_empty() {
        return why.to_string();
    }
    format!("{why}. Its log ({}) ends:\n{}", log.display(), inert(&tail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_background_session_takes_every_argument_but_the_program_and_bg() {
        let argv = ["haest", "--bg", "-m", "a:b", "fix it"].map(OsString::from);
        let args = own_args(argv.into_iter());
        assert_eq!(args, ["-m", "a:b", "fix it"].map(OsString::from));
    }
}
