//! Running a real program. Children get their own process group so a timeout
//! or an interrupt kills the whole tree (`npm run dev` spawning node spawning
//! esbuild), not just bash.

use std::{
    io, panic,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    sync::Arc,
    time::Duration,
};

use haest_core::{
    __private::{Group, signal_group},
    ChildEnv,
    workspace::{EXIT_NOT_FOUND, ExecOptions, ExecResult, OutputChunks},
};
use tokio::{io::AsyncWriteExt, process::Command};

use super::pipe::{Listener, Sink, drain, take};

/// After a kill, how long the pipes may stay open (a grandchild that left the
/// group still holds them) before the result is returned without them.
const DRAIN_GRACE: Duration = Duration::from_secs(2);

/// Where a bare name is looked up when the host hands in no `PATH`: the
/// system's default, as `execvp` does. The child still gets no `PATH`.
const DEFAULT_PATH: &str = "/usr/bin:/bin";

/// Where `program` would run from: a path with a slash is taken from `cwd`,
/// a bare name is looked up on `env`'s `PATH`, else on [`DEFAULT_PATH`].
pub(super) fn which(program: &str, cwd: &Path, env: &ChildEnv) -> Option<PathBuf> {
    if program.is_empty() {
        return None;
    }
    if program.contains('/') {
        let p = cwd.join(program);
        return is_executable(&p).then_some(p);
    }
    let path = env.get("PATH").unwrap_or(DEFAULT_PATH);
    std::env::split_paths(path)
        .map(|dir| dir.join(program))
        .find(|p| is_executable(p))
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The shell's exit code for a status: the code, or 128 + the signal that ended it.
fn exit_code(status: ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .or_else(|| status.signal().map(|s| 128 + s))
        .unwrap_or(-1)
}

/// Why `program` did not start in `cwd`. The OS answers a missing working
/// directory with the same ENOENT as a missing program: the directory is
/// named when it is the one missing.
fn not_started(program: &str, cwd: &Path, e: &io::Error) -> ExecResult {
    let exit_code = match e.kind() {
        io::ErrorKind::NotFound => EXIT_NOT_FOUND,
        _ => 126,
    };
    let stderr = if e.kind() == io::ErrorKind::NotFound && !cwd.is_dir() {
        format!("{}: no such directory to run in", cwd.display())
    } else {
        format!("{program}: {e}")
    };
    ExecResult {
        stderr,
        exit_code,
        ..Default::default()
    }
}

/// Spawn `program args...` in its own process group, with `env` and nothing
/// else, and collect its output (or hand it to `stream` as it arrives: then the
/// result carries none). Its stdin is `stdin`, written whole and then closed,
/// or empty. The deadline and the cancel token both kill the group, as does
/// a drop of the call before it ends; while it runs, the group is one
/// [`end_children`](haest_core::children::end_children) ends.
/// A panic in `stream` goes on once the call has cleaned up, as the trait's
/// default raises it once the command has ended.
pub(super) async fn spawn_collect(
    program: &Path,
    args: &[String],
    opts: ExecOptions,
    stream: Option<OutputChunks>,
    env: &ChildEnv,
    stdin: Option<Vec<u8>>,
) -> ExecResult {
    let shown = program.display().to_string();
    let mut cmd = Command::new(program);
    let input = if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    cmd.args(args)
        .current_dir(&opts.cwd)
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear()
        .envs(env.vars().iter().map(|(k, v)| (k, v)))
        .env("TERM", "dumb")
        .env("NO_COLOR", "1")
        .process_group(0)
        .kill_on_drop(true);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return not_started(&shown, &opts.cwd, &e),
    };
    let pid = child.id().unwrap_or(0);
    let mut group = Group::enter(pid);
    let (out, err): (Sink, Sink) = Default::default();
    let listener = stream.map(|s| Arc::new(Listener::new(s)));
    // Held in a set, never detached: a dropped call drops the set, which
    // aborts them.
    let mut readers = tokio::task::JoinSet::new();
    readers.spawn(drain(
        child.stdout.take().expect("piped"),
        out.clone(),
        listener.clone(),
    ));
    readers.spawn(drain(
        child.stderr.take().expect("piped"),
        err.clone(),
        listener.clone(),
    ));
    if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
        // Closed once written, so the child reads its end. A child that
        // exits without reading it refuses the rest: that is its business,
        // not a failure of the call.
        readers.spawn(async move {
            if pipe.write_all(&bytes).await.is_ok() {
                pipe.shutdown().await.ok();
            }
        });
    }

    let mut timed_out = false;
    let status = {
        // Done = both pipes closed (a background job may hold them), the
        // input written or refused, AND the child exited. Waited on LAST: an exited child stays a zombie until
        // then, so its pid and its group id stay ours for the kills below (a
        // reaped pid may already be another process's).
        let finished = async {
            while readers.join_next().await.is_some() {}
            child.wait().await
        };
        tokio::pin!(finished);
        tokio::select! {
            s = &mut finished => s.ok(),
            _ = tokio::time::sleep(opts.timeout) => {
                timed_out = true;
                signal_group(pid, libc::SIGKILL);
                tokio::time::timeout(DRAIN_GRACE, &mut finished).await.ok().and_then(Result::ok)
            }
            _ = opts.cancel.cancelled() => {
                signal_group(pid, libc::SIGKILL);
                tokio::time::timeout(DRAIN_GRACE, &mut finished).await.ok().and_then(Result::ok)
            }
        }
    };
    // It ended, or was killed above: the run was not dropped. Before the
    // await below: a reaped child's pid is no longer ours to kill.
    group.done();
    // The pipes are this call's no longer. A process that left the group may
    // hold them for good: stop reading, so nothing reaches `stream` after the
    // return and nothing more is kept. It gets SIGPIPE if it writes again.
    readers.shutdown().await;
    // The child is reaped and nothing reads for it: the caller's own panic
    // in `stream` goes on now.
    if let Some(panic) = listener.and_then(|l| l.take_panic()) {
        panic::resume_unwind(panic);
    }
    ExecResult {
        stdout: take(&out),
        stderr: take(&err),
        exit_code: status.map_or(128 + libc::SIGKILL, exit_code),
        timed_out,
    }
}

#[cfg(test)]
mod tests;
