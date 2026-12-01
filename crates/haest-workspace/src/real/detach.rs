//! EXPERIMENTAL: the real workspace's detached jobs ([`Detach`]): a job a
//! durable run starts, which outlives this process.
//!
//! The job runs under a small bash wrapper, in its own process group, its
//! stdout and stderr appended to its output file. The wrapper runs the
//! command as `bash -c` does for any job, then writes its exit code to the
//! exit file and kills what the command left behind in its group (a
//! `server &`): the job is over, so nothing of it runs on unseen. Beside the
//! command it runs a watchdog that kills the group once the lease file stayed
//! the same for the lease's time: a job whose conversation is never resumed
//! does not run for good.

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
/// seconds, `$4` the command. The watchdog looks at the lease every 10 s
/// (every second for a lease under 10 s); it finds `sleep` on the system's
/// own dirs, whatever the job's PATH is.
const WRAPPER: &str = r#"exit_file=$1 lease=$2 ttl=$3
(
  PATH=/bin:/usr/bin
  tick=10
  [ "$ttl" -lt "$tick" ] && tick=1
  last= idle=0
  while sleep "$tick"; do
    now=
    read -r now < "$lease"
    if [ "$now" != "$last" ]; then last=$now idle=0; else idle=$((idle + tick)); fi
    if [ "$idle" -ge "$ttl" ]; then
      [ -e "$exit_file" ] || printf 'expired\n' > "$exit_file"
      kill -KILL 0
    fi
  done
) </dev/null >/dev/null 2>&1 &
"$BASH" -c "$4"
code=$?
printf '%s\n' "$code" > "$exit_file"
kill -KILL 0
"#;

/// How long a kill waits for the job's process to be gone.
const KILL_WAIT: Duration = Duration::from_secs(2);

/// The real workspace's [`Detach`]: its children get the workspace's
/// [`ChildEnv`] and nothing else, as every child it starts.
#[derive(Debug)]
pub(crate) struct RealDetach {
    pub(crate) env: ChildEnv,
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
        let err = out.try_clone()?;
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
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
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
