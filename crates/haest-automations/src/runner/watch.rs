//! What a rule listens to on this machine: its files (files.rs), a process,
//! a Unix socket.

mod files;
#[cfg(unix)]
mod socket;

use std::{fmt, io, sync::Arc, time::Duration};

use super::Lines;
use crate::{Change, Watch};

/// How often to look whether a process is still there.
const PROCESS: Duration = Duration::from_millis(500);

/// How often to look at what the system says nothing of: files where it
/// tells of no changes, a directory or a socket that somebody removed.
const LOOK: Duration = Duration::from_secs(5);

/// Where what a [`Watch`] hears goes.
#[derive(Clone)]
pub struct News {
    lines: Lines,
    changed: Arc<dyn Fn(Vec<Change>) + Send + Sync>,
}

impl News {
    /// Lines of a socket go to `lines`, changes of files to `changed`.
    pub fn new(lines: Lines, changed: impl Fn(Vec<Change>) + Send + Sync + 'static) -> Self {
        Self {
            lines,
            changed: Arc::new(changed),
        }
    }

    /// Where the lines go.
    pub fn lines(&self) -> &Lines {
        &self.lines
    }

    /// These files changed: all that did in a short while, in one call.
    pub fn changed(&self, changes: Vec<Change>) {
        (self.changed)(changes);
    }
}

impl fmt::Debug for News {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("News").finish_non_exhaustive()
    }
}

/// Listen to `watch` on this machine until the future is dropped, or the
/// process it is for is gone. A relative path starts at the current directory.
///
/// - Files: what the system says is a hint alone; what changed is found by
///   comparing each file's size, time and number with those before. A burst
///   is one call: after half a second with nothing more, 10 s at most.
///   `.git`, `target` and `node_modules` are left out unless a pattern names
///   them, and no link is followed. A directory that is not there has no
///   files in it until it is. Without the feature `watch`, or where the
///   system tells of no changes, it looks every 5 s.
/// - A process: one that is gone already ends at once.
/// - A socket: for this user (mode 0600) and root alone, and removed at the
///   end.
///
/// # Errors
///
/// More than 100,000 files match, or more than a million are where it looks;
/// another program has the socket, or somebody removed it; this system has
/// none of it.
pub async fn run_watch(watch: Watch, news: News) -> io::Result<()> {
    match watch {
        Watch::Files(files) => files::watch(files, news).await,
        Watch::Process { pid } => {
            while is_there(pid)? {
                tokio::time::sleep(PROCESS).await;
            }
            Ok(())
        }
        #[cfg(unix)]
        Watch::Socket { path } => socket::listen(&crate::rule::at_home(&path), news.lines()).await,
        #[cfg(not(unix))]
        Watch::Socket { .. } => Err(not_here("a Unix socket")),
    }
}

#[cfg(not(unix))]
fn not_here(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("{what} cannot be listened to on this system"),
    )
}

#[cfg(unix)]
fn is_there(pid: u32) -> io::Result<bool> {
    use rustix::{io::Errno, process};
    let pid = (i32::try_from(pid).ok()).and_then(process::Pid::from_raw);
    let pid = pid.ok_or_else(|| io::Error::other("this is no process's number"))?;
    match process::test_kill_process(pid) {
        // Another user's is there too.
        Ok(()) | Err(Errno::PERM) => Ok(true),
        Err(Errno::SRCH) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[cfg(not(unix))]
fn is_there(_: u32) -> io::Result<bool> {
    Err(not_here("a process"))
}
