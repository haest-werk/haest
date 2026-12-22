//! A command as a process of this machine.

use std::{io, process::Stdio, time::Duration};

use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command as Process},
};

use super::{Command, Lines};
use crate::Answer;

/// The most of a command's output that is kept, in bytes: past it, only the
/// end is read on.
const MAX_OUTPUT: u64 = 2 * 1024 * 1024;

/// How long after its end a command's output is read on: something it left
/// behind may hold it open for ever.
const LEFT_OPEN: Duration = Duration::from_secs(1);

/// Run `command` as a process, in `sh` unless it names a shell. It leads a
/// process group of its own. What it leaves behind there is killed at its
/// end, and all of it when the future is dropped.
///
/// # Errors
///
/// It could not start, or what it printed could not be read.
pub async fn run_process(command: Command, lines: Option<Lines>) -> Result<Answer, String> {
    let shell = command.script.shell.as_deref().unwrap_or("sh");
    let mut process = Process::new(shell);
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
    let mut child = (process.spawn()).map_err(|e| format!("`{shell}` did not start: {e}"))?;
    let mut group = Group::of(&child);
    let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (Some(mut stdin), Some(stdout), Some(stderr)) = pipes else {
        return Err("it has no pipes".into());
    };
    let write = async move {
        if let Some(input) = command.input {
            // A command that does not read it closes it: no failure.
            let _ = stdin.write_all(input.to_string().as_bytes()).await;
        }
    };
    let (mut printed, mut errors) = (Vec::new(), Vec::new());
    let print = async {
        match &lines {
            Some(lines) => each_line(stdout, lines).await,
            None => keep(stdout, &mut printed).await,
        }
    };
    let read = async {
        let ((), printed, errors) = tokio::join!(write, print, keep(stderr, &mut errors));
        printed.and(errors)
    };
    let status = {
        let mut read = std::pin::pin!(read);
        let could_not = |e: io::Error| format!("what it printed could not be read: {e}");
        tokio::select! {
            read = &mut read => {
                read.map_err(could_not)?;
                child.wait().await
            }
            status = child.wait() => {
                match tokio::time::timeout(LEFT_OPEN, read).await {
                    Ok(read) => read.map_err(could_not)?,
                    Err(_) => group.kill(),
                }
                status
            }
        }
    };
    group.0 = None;
    let status = status.map_err(|e| e.to_string())?;
    // A shell's own way to say that a signal ended a command.
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    let signal: Option<i32> = None;
    let code = (status.code()).unwrap_or_else(|| 128 + signal.unwrap_or(0));
    let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    Ok(Answer::new(code, text(printed), text(errors)))
}

/// Read all of `from`, and keep its first [`MAX_OUTPUT`] bytes.
async fn keep(mut from: impl AsyncRead + Unpin, kept: &mut Vec<u8>) -> io::Result<()> {
    (&mut from).take(MAX_OUTPUT).read_to_end(kept).await?;
    // Read on, or the command waits for ever to print the rest.
    tokio::io::copy(&mut from, &mut tokio::io::sink()).await?;
    Ok(())
}

async fn each_line(from: impl AsyncRead + Unpin, lines: &Lines) -> io::Result<()> {
    let (mut from, mut line) = (BufReader::new(from), Vec::new());
    loop {
        line.clear();
        // One that never ends is cut, not collected.
        if (&mut from)
            .take(MAX_OUTPUT)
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
