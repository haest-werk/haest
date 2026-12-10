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
//! That cut writes its line (`[haest: ...]`) over the file's start, then
//! cuts the file down to that line. What the job prints meanwhile lands
//! after the line, or goes with what came before it: never ahead of it.
//! The job's writes are appends, so a cut that empties the file first and
//! appends the line after it can take one of them in between, and the model
//! would read that output as printed after the cut.
//!
//! The cut stays on the file's inode, and the job may print past a reader's
//! offset again before the reader looks, so neither the inode nor the size
//! tells a reader the file was cut. Nor does the line: every cut writes the
//! same one, and a job may print it itself. So the watchdog adds a byte to
//! the cut count file as each cut begins and another once it is done
//! ([`Detach::cuts`]): odd while one is under way.
//!
//! A cut runs while the watchdog holds the lock dir beside the count
//! (`cuts.lock`: one `mkdir` of it wins). Before the wrapper writes the
//! exit file it takes the lock (two seconds at most), kills the watchdog
//! and gives the lock back, so once the end is written no cut is under way,
//! none begins, and the job's dir holds what it holds from then on. A cut
//! that holds the lock past those two seconds (a disk that stalls) is the
//! one exception: its `dd` may still run after the end is written, until
//! the wrapper kills the group.
//!
//! A count byte the disk has no room for: without the first, no cut
//! begins; without the last, the watchdog keeps the lock and adds it at its
//! next look, so the count reads under way meanwhile (a watch reads nothing
//! new, a resume waits once) and no later cut begins before it. One still
//! not added once the job ends counts as not done, though the file was
//! cut: a reader whose offset the cut file is shorter than starts over by
//! its size, but one whose offset is inside the file's line (or that the
//! job printed past again) reads on from it.
//!
//! The wrapper, the watchdog and the `cat` outlive a TERM, HUP, INT, QUIT,
//! USR1, USR2, PIPE or ALRM sent to the group (the command's `kill 0`, a
//! supervisor's TERM): such a signal is the command's to answer, and the
//! job still ends with its exit code and its lease. Any other signal sent to
//! the group (KILL, which no process can catch, or one not named here) can
//! end them with the command. Whoever writes the exit file first wins
//! (`set -C`): the wrapper's code, the watchdog's `expired` or a kill's
//! `killed`.
//!
//! Once a job has ended, its output file can be cut down to its end
//! ([`Detach::cut`]): written whole beside it, then renamed over it.

use std::{
    io::{self, SeekFrom, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use async_trait::async_trait;
use haest_core::{
    __private::signal_group,
    ChildEnv, now_ms,
    workspace::{Cuts, Detach, DetachedProcess, DetachedState, JobFiles},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use super::{exec, process};

/// The wrapper: `$1` the exit file, `$2` the lease file, `$3` the lease in
/// seconds, `$4` the command, `$5` the output file, `$6` its cap in bytes,
/// `$7` where the pipe's name goes while it opens, `$8` where its own tools
/// are looked for first, `$9` the cut count file (its lock dir beside it,
/// `$9.lock`), `$10` how many times it tries that lock, 0.05 s apart,
/// before it writes the end anyway. Its stdout is the output file (appended), its stderr
/// nothing: its own notices (bash's `Terminated` for a command a signal
/// ended) are not the command's output.
/// The watchdog looks every second; its tools, the writer's and the
/// wrapper's come from the system's own dirs, then the job's PATH (a system
/// that keeps them elsewhere, NixOS or Guix); the command keeps the job's
/// PATH. Where no pipe can be made, the command writes to the file itself.
const WRAPPER: &str = r#"exit_file=$1 lease=$2 ttl=$3 out=$5 cap=$6 fifo=$7 tools=$8${PATH:+:$PATH} cuts=$9 lock_tries=${10}
trap ':' TERM HUP INT QUIT USR1 USR2 PIPE ALRM
(
  trap '' TERM HUP INT QUIT USR1 USR2 PIPE ALRM
  PATH=$tools
  last= idle=0 open=
  printf -v note '[haest: this job printed more than %s bytes, so what came before this line was cut]\n' "$cap"
  while sleep 1; do
    now=
    read -r now < "$lease"
    if [ "$now" != "$last" ]; then last=$now idle=0; else idle=$((idle + 1)); fi
    if [ "$idle" -ge "$ttl" ]; then
      (set -C; printf 'expired\n' > "$exit_file") 2>/dev/null
      kill -KILL 0
    fi
    if [ -n "$open" ]; then
      printf x >> "$cuts" && open= && rmdir "$cuts.lock"
      continue
    fi
    size=$(wc -c < "$out")
    if [ "${size:-0}" -gt "$cap" ] && mkdir "$cuts.lock"; then
      if printf x >> "$cuts"; then
        printf '%s' "$note" 1<> "$out"
        dd if=/dev/null of="$out" bs=1 seek=${#note}
        printf x >> "$cuts" || open=1
      fi
      [ -n "$open" ] || rmdir "$cuts.lock"
    fi
  done
) </dev/null >/dev/null 2>&1 &
watchdog=$!
writer=
PATH=$tools rm -f "$fifo"
if PATH=$tools mkfifo -m 600 "$fifo" 2>/dev/null; then
  ( trap '' TERM HUP INT QUIT USR1 USR2 PIPE ALRM; PATH=$tools; exec cat < "$fifo" ) &
  writer=$!
  exec 3> "$fifo"
  PATH=$tools rm -f "$fifo"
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
  PATH=$tools sleep 0.05
  n=$((n + 1))
done
n=0
until PATH=$tools mkdir "$cuts.lock" 2>/dev/null || [ "$n" -ge "$lock_tries" ]; do
  PATH=$tools sleep 0.05
  n=$((n + 1))
done
kill -KILL "$watchdog" 2>/dev/null
PATH=$tools rmdir "$cuts.lock" 2>/dev/null
(set -C; printf '%s\n' "$code" > "$exit_file") 2>/dev/null
kill -KILL 0
"#;

/// How big a job's output file grows before its watchdog cuts it back: 64 MB.
pub(crate) const OUTPUT_CAP: u64 = 64 * 1024 * 1024;

/// Where the wrapper looks for its own tools first: the system's dirs.
pub(crate) const TOOL_DIRS: &str = "/bin:/usr/bin";

/// How many times, 0.05 s apart (two seconds at most), the wrapper tries
/// the cut lock after the command ends before it writes the job's end
/// anyway: a cut holding the lock past that is the documented exception
/// (its `dd` may still run until the wrapper kills the group).
pub(crate) const LOCK_TRIES: u32 = 40;

/// How long a kill waits for the job's process to be gone.
const KILL_WAIT: Duration = Duration::from_secs(2);

/// The real workspace's [`Detach`]: its children get the workspace's
/// [`ChildEnv`] and nothing else, as every child it starts.
#[derive(Debug)]
pub(crate) struct RealDetach {
    pub(crate) env: ChildEnv,
    /// How big a job's output file grows before it is cut back (bytes).
    pub(crate) cap: u64,
    /// Where the wrapper looks for its own tools first ([`TOOL_DIRS`]).
    pub(crate) tool_dirs: String,
    /// How many times the wrapper tries the cut lock before writing the
    /// job's end anyway ([`LOCK_TRIES`]); a test holding a cut sets more,
    /// so its wait ends by event, not by clock.
    pub(crate) lock_tries: u32,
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

/// The watchdog's cut count: a byte as each cut begins, one once it is done.
fn cut_count(files: &JobFiles) -> PathBuf {
    files.dir().join("cuts")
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
        // A job that ran here before is over: its end, its output, its
        // cuts and the lock it ended holding are not this one's.
        let lock = cut_count(files).with_extension("lock");
        for old in [files.exit(), files.output(), cut_count(files), lock] {
            let removed = if old.is_dir() {
                std::fs::remove_dir(old)
            } else {
                std::fs::remove_file(old)
            };
            match removed {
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
            .arg(&self.tool_dirs)
            .arg(cut_count(files))
            .arg(self.lock_tries.to_string())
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
                signal_group(pid, libc::SIGKILL);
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
        signal_group(process.pid, libc::SIGKILL);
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

    async fn cuts(&self, files: &JobFiles) -> io::Result<Cuts> {
        let marks = match tokio::fs::metadata(cut_count(files)).await {
            Ok(m) => m.len(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
            Err(e) => return Err(e),
        };
        // A cut a kill broke off never ends: once the end is written, it
        // counts as not done.
        Ok(if marks % 2 == 1 && ended(files).await.is_none() {
            Cuts::UnderWay
        } else {
            Cuts::Settled(marks / 2)
        })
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

    async fn cut(&self, files: &JobFiles, from: u64, head: &[u8]) -> io::Result<u64> {
        let mut old = tokio::fs::File::open(files.output()).await?;
        old.seek(SeekFrom::Start(from)).await?;
        // Written whole beside it, then renamed over it: a stop part way
        // leaves the old file.
        let part = files.dir().join("output.cut");
        let mut new = tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&part)
            .await?;
        let written = async {
            new.write_all(head).await?;
            let kept = tokio::io::copy(&mut old, &mut new).await?;
            new.flush().await?;
            io::Result::Ok(head.len() as u64 + kept)
        }
        .await;
        let renamed = match written {
            Ok(size) => tokio::fs::rename(&part, files.output())
                .await
                .map(|()| size),
            Err(e) => Err(e),
        };
        if renamed.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
        }
        renamed
    }
}

#[cfg(test)]
mod tests;
