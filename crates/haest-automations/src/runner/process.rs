//! A command as a process of this machine.

use std::{
    io,
    process::Stdio,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Duration,
};

use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command as Process},
};

use super::Lines;
use crate::{Answer, Command};

/// The most of a command's output that is kept, in bytes: its end.
const MAX_OUTPUT: usize = 2 * 1024 * 1024;

/// How long what a command left behind may still print after its end. Then
/// it is killed, and output nothing more comes from is given up.
const LEFT_OPEN: Duration = Duration::from_secs(1);

/// Run `command` as a process, in `sh` unless it names a shell. It is killed
/// when the future is dropped. Of each of its two outputs the last 2 MiB are
/// kept, from the start of a line; with `lines`, its standard output goes there instead, a longer line
/// in pieces.
///
/// On unix it leads a process group of its own, and what it leaves behind
/// there is killed too: a second after its end at the latest.
///
/// # Errors
///
/// It could not start, or what it printed could not be read.
pub async fn run_process(command: Command, lines: Option<Lines>) -> io::Result<Answer> {
    let shell = command.script.shell.as_deref().unwrap_or("sh");
    let mut process = Process::new(shell);
    if command.env_clear {
        process.env_clear();
    }
    process
        .arg("-c")
        .arg(&command.script.run)
        .envs(command.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    process.process_group(0);
    if let Some(dir) = &command.script.working_directory {
        process.current_dir(dir);
    }
    let mut child = (process.spawn())
        .map_err(|e| io::Error::new(e.kind(), format!("`{shell}` did not start: {e}")))?;
    let mut group = Group::of(&child);
    let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (Some(mut stdin), Some(stdout), Some(stderr)) = pipes else {
        return Err(io::Error::other("it has no pipes"));
    };
    let write = async move {
        if let Some(input) = command.input {
            // A command that does not read it closes it: no failure.
            let _ = stdin.write_all(format!("{input}\n").as_bytes()).await;
        }
    };
    let (mut printed, mut errors) = (Vec::new(), Vec::new());
    let heard = AtomicUsize::new(0);
    let print = async {
        match &lines {
            Some(lines) => each_line(stdout, lines, &heard).await,
            None => keep(stdout, &mut printed).await,
        }
    };
    let read = async {
        let ((), printed, errors) = tokio::join!(write, print, keep(stderr, &mut errors));
        printed.and(errors)
    };
    let status = {
        let mut read = std::pin::pin!(read);
        tokio::select! {
            read = &mut read => {
                read?;
                child.wait().await
            }
            status = child.wait() => {
                let mut before = usize::MAX;
                loop {
                    if let Ok(read) = tokio::time::timeout(LEFT_OPEN, &mut read).await {
                        break read?;
                    }
                    group.kill();
                    // Something that left the group too may hold it open.
                    let now = heard.load(Relaxed);
                    if now == before {
                        break;
                    }
                    before = now;
                }
                status
            }
        }
    };
    group.kill();
    let status = status?;
    // A shell's own way to say that a signal ended a command.
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    let signal: Option<i32> = None;
    let code = (status.code()).unwrap_or_else(|| 128 + signal.unwrap_or(0));
    let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    Ok(Answer::new(code, text(printed), text(errors)))
}

/// Read all of `from`, and keep the whole lines in its last [`MAX_OUTPUT`]
/// bytes: half of one could be half of a secret, which nothing finds. Of a
/// line longer than that its end is kept.
async fn keep(mut from: impl AsyncRead + Unpin, kept: &mut Vec<u8>) -> io::Result<()> {
    let mut cut = false;
    loop {
        let more = from.read_buf(kept).await? > 0;
        let over = kept.len().saturating_sub(MAX_OUTPUT);
        if over > if more { MAX_OUTPUT } else { 0 } {
            kept.drain(..over);
            cut = true;
        }
        if !more {
            let first = kept.iter().position(|byte| cut && *byte == b'\n');
            let rest = first.map_or(0, |end| end + 1);
            if rest < kept.len() {
                kept.drain(..rest);
            }
            return Ok(());
        }
    }
}

/// Hand on the lines of `from`, and count them in `heard`.
pub(super) async fn each_line(
    from: impl AsyncRead + Unpin,
    lines: &Lines,
    heard: &AtomicUsize,
) -> io::Result<()> {
    let (mut from, mut line) = (BufReader::new(from), Vec::new());
    loop {
        line.clear();
        // One that never ends is cut, not collected.
        if (&mut from)
            .take(MAX_OUTPUT as u64)
            .read_until(b'\n', &mut line)
            .await?
            == 0
        {
            return Ok(());
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\n', '\r']);
        if !text.trim().is_empty() {
            lines.line(text);
        }
        heard.fetch_add(1, Relaxed);
        // A command that prints without end leaves room for others.
        tokio::task::yield_now().await;
    }
}

/// A process and all it started, by the number of its leader: killed
/// together, unless it is over (None).
struct Group(Option<u32>);

impl Group {
    fn of(child: &Child) -> Self {
        Self(child.id())
    }

    fn kill(&mut self) {
        let leader = self.0.take();
        #[cfg(unix)]
        if let Some(leader) = leader
            .and_then(|id| i32::try_from(id).ok())
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process_group(leader, rustix::process::Signal::KILL);
        }
        #[cfg(not(unix))]
        let _ = leader;
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
    }
}
