//! EXPERIMENTAL: the real workspace's detached jobs ([`Detach`]): a job a
//! durable run starts, which outlives this process.
//!
//! The job runs under a small bash wrapper, in its own process group. The
//! command's stdout and stderr go through a pipe to a `cat` that appends to
//! the output file: a regular file would be cut short by a command that
//! opens `/dev/stderr` itself (on Linux that reopens the file). The wrapper
//! runs the command as `bash -c` does for any job; once it ends, the wrapper
//! asks what the command left in its group (a `server &`) to stop (TERM),
//! lets the pipe drain (a second at most), writes the exit code to the exit
//! file, and kills the group: the job is over, so nothing of it runs on
//! unseen. Beside the command it runs a watchdog that kills the group once
//! the lease file stayed the same for the lease's time (a job whose
//! conversation is never resumed does not run for good) and cuts the output
//! file back once it grows past its cap.
//!
//! The wrapper, the watchdog and the `cat` outlive a TERM, HUP or INT sent to
//! the group (the command's `kill 0`, a supervisor's TERM): such a signal is
//! the command's to answer, and the job still ends with its exit code and
//! its lease. Whoever writes the exit file first wins (`set -C`): the
//! wrapper's code, the watchdog's `expired` or a kill's `killed`.

use std::{
    io::{self, SeekFrom, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    process::Stdio,
    time::Duration,
};

use async_trait::async_trait;
use haest_core::{
    ChildEnv, now_ms,
    workspace::{Detach, DetachedProcess, DetachedState, JobFiles},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::{exec, process};

/// The wrapper: `$1` the exit file, `$2` the lease file, `$3` the lease in
/// seconds, `$4` the command, `$5` the output file, `$6` its cap in bytes,
/// `$7` where the pipe's name goes while it opens. Its stdout is the output
/// file (appended), its stderr nothing: its own notices (bash's
/// `Terminated` for a command a signal ended) are not the command's output.
/// The watchdog looks every second; its tools and the wrapper's come from
/// the system's own dirs, whatever the job's PATH is (the command keeps it).
/// Where no pipe can be made, the command writes to the file itself.
const WRAPPER: &str = r#"exit_file=$1 lease=$2 ttl=$3 out=$5 cap=$6 fifo=$7
trap ':' TERM HUP INT
(
  trap '' TERM HUP INT
  PATH=/bin:/usr/bin
  last= idle=0
  while sleep 1; do
    now=
    read -r now < "$lease"
    if [ "$now" != "$last" ]; then last=$now idle=0; else idle=$((idle + 1)); fi
    if [ "$idle" -ge "$ttl" ]; then
      (set -C; printf 'expired\n' > "$exit_file") 2>/dev/null
      kill -KILL 0
    fi
    size=$(wc -c < "$out")
    if [ "${size:-0}" -gt "$cap" ]; then
      : > "$out"
      printf '[haest: this job printed more than %s bytes, so what came before this line was cut]\n' "$cap" >> "$out"
    fi
  done
) </dev/null >/dev/null 2>&1 &
writer=
PATH=/bin:/usr/bin rm -f "$fifo"
if PATH=/bin:/usr/bin mkfifo -m 600 "$fifo" 2>/dev/null; then
  ( trap '' TERM HUP INT; exec cat < "$fifo" ) &
  writer=$!
  exec 3> "$fifo"
  PATH=/bin:/usr/bin rm -f "$fifo"
  "$BASH" -c "$4" >&3 2>&3 3>&-
  code=$?
  exec 3>&-
else
  "$BASH" -c "$4" 2>&1
  code=$?
fi
kill -TERM 0
n=0
while [ -n "$writer" ] && [ "$n" -lt 20 ] && kill -0 "$writer" 2>/dev/null; do
  PATH=/bin:/usr/bin sleep 0.05
  n=$((n + 1))
done
(set -C; printf '%s\n' "$code" > "$exit_file") 2>/dev/null
kill -KILL 0
"#;

/// How big a job's output file grows before its watchdog cuts it back: 64 MB.
pub(crate) const OUTPUT_CAP: u64 = 64 * 1024 * 1024;

/// How long a kill waits for the job's process to be gone.
const KILL_WAIT: Duration = Duration::from_secs(2);

/// The real workspace's [`Detach`]: its children get the workspace's
/// [`ChildEnv`] and nothing else, as every child it starts.
#[derive(Debug)]
pub(crate) struct RealDetach {
    pub(crate) env: ChildEnv,
    /// How big a job's output file grows before it is cut back (bytes).
    pub(crate) cap: u64,
}

/// How the exit file says the job ended; None while it says nothing (not
/// there yet, or caught mid-write).
async fn ended(files: &JobFiles) -> Option<DetachedState> {
    let text = tokio::fs::read_to_string(files.exit()).await.ok()?;
    match text.trim() {
        "killed" => Some(DetachedState::Killed),
        "expired" => Some(DetachedState::Expired),
        code => code.parse().ok().map(DetachedState::Exited),
    }
}

/// `dir`, made if missing, for its owner alone.
fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

#[async_trait]
impl Detach for RealDetach {
    async fn start(
        &self,
        command: &str,
        cwd: &Path,
        files: &JobFiles,
        lease: Duration,
    ) -> io::Result<DetachedProcess> {
        // The wrapper runs in the job's cwd: every path it gets is whole.
        let files = &JobFiles::new(std::path::absolute(files.dir())?);
        private_dir(files.dir())?;
        // A job that ran here before is over: its end and its output are
        // not this one's.
        for old in [files.exit(), files.output()] {
            match std::fs::remove_file(old) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        std::fs::write(files.lease(), now_ms().to_string())?;
        let out = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(files.output())?;
        let bash = exec::which("bash", cwd, &self.env)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "bash: command not found"))?;
        let mut cmd = tokio::process::Command::new(bash);
        cmd.arg("-c")
            .arg(WRAPPER)
            .arg("haest-job")
            .arg(files.exit())
            .arg(files.lease())
            .arg(lease.as_secs().max(1).to_string())
            .arg(command)
            .arg(files.output())
            .arg(self.cap.to_string())
            .arg(files.dir().join("pipe"))
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(Stdio::null())
            .env_clear()
            .envs(self.env.vars().iter().map(|(k, v)| (k, v)))
            .env("TERM", "dumb")
            .env("NO_COLOR", "1")
            .process_group(0)
            .kill_on_drop(false);
        let mut child = cmd.spawn()?;
        let pid = child
            .id()
            .ok_or_else(|| io::Error::other("the job was gone before it was seen"))?;
        let started = process::started(pid);
        // Reaped here while this process lives, so its end leaves no zombie
        // holding its pid; nothing else waits on it.
        tokio::spawn(async move {
            let _ = child.wait().await;
        });
        match started {
            Some(started) => Ok(DetachedProcess::new(pid, started)),
            None => {
                exec::kill_group(pid);
                Err(io::Error::other(
                    "this system does not say when a process started, so a job could not be found again",
                ))
            }
        }
    }

    async fn state(&self, process: &DetachedProcess, files: &JobFiles) -> DetachedState {
        if let Some(end) = ended(files).await {
            return end;
        }
        if process::started(process.pid).as_deref() == Some(process.started.as_str()) {
            return DetachedState::Running;
        }
        // It may have ended between the two looks: its exit file is written
        // before it exits.
        ended(files).await.unwrap_or(DetachedState::Unknown)
    }

    async fn kill(&self, process: &DetachedProcess, files: &JobFiles) -> bool {
        if self.state(process, files).await != DetachedState::Running {
            return false;
        }
        exec::kill_group(process.pid);
        // Its end is reported once it is gone (and reaped, when this
        // process started it), as a job on pipes: a short wait.
        let deadline = std::time::Instant::now() + KILL_WAIT;
        while process::started(process.pid).as_deref() == Some(process.started.as_str())
            && std::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // Said so, unless the job's own end got there first.
        let said = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(files.exit());
        if let Ok(mut file) = said {
            let _ = file.write_all(b"killed\n");
        }
        true
    }

    async fn read(&self, files: &JobFiles, from: u64, max: usize) -> io::Result<Vec<u8>> {
        let mut file = match tokio::fs::File::open(files.output()).await {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        file.seek(SeekFrom::Start(from)).await?;
        let mut bytes = Vec::new();
        file.take(max as u64).read_to_end(&mut bytes).await?;
        Ok(bytes)
    }

    async fn size(&self, files: &JobFiles) -> io::Result<u64> {
        match tokio::fs::metadata(files.output()).await {
            Ok(m) => Ok(m.len()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
            Err(e) => Err(e),
        }
    }

    async fn hold(&self, files: &JobFiles) -> io::Result<()> {
        tokio::fs::write(files.lease(), now_ms().to_string()).await
    }

    async fn remove(&self, files: &JobFiles) -> io::Result<()> {
        match tokio::fs::remove_dir_all(files.dir()).await {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            done => done,
        }
    }
}

#[cfg(test)]
mod tests;
