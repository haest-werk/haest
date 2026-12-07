//! A child process a test started, killed and reaped however the test ends
//! (an assertion that fails, a timeout, a panic), so a failing test leaves
//! no process behind: not haest, nor a tool it runs. Every haest a test
//! spawns is held in one.
//!
//! What it cannot reach:
//! - a test binary that is killed (SIGKILL, a runner's timeout) or aborts
//!   runs no drop: its haest and their tools run on;
//! - a process that left the tree before the drop (a daemon's double
//!   fork, a tool haest left behind when it exited on its own) has init as
//!   its parent, and is not found under the child.

use std::{
    io::{self, Read},
    ops::{Deref, DerefMut},
    process::{Child, Command, Output},
    time::{Duration, Instant},
};

pub(crate) struct Reaped(pub(crate) Child);

impl Reaped {
    /// [`Child::wait_with_output`], the child still held while it runs.
    pub(crate) fn wait_with_output(mut self) -> io::Result<Output> {
        drop(self.0.stdin.take());
        let stderr = self.0.stderr.take();
        let err = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut stderr) = stderr {
                stderr.read_to_end(&mut buf)?;
            }
            io::Result::Ok(buf)
        });
        let mut stdout = Vec::new();
        if let Some(mut out) = self.0.stdout.take() {
            out.read_to_end(&mut stdout)?;
        }
        let stderr = err.join().expect("the stderr reader panicked")?;
        let status = self.0.wait()?;
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    }

    /// `sig` to the child while it is not yet reaped, so its pid is still
    /// its own: true when sent.
    pub(crate) fn signal(&mut self, sig: i32) -> bool {
        matches!(self.0.try_wait(), Ok(None))
            && i32::try_from(self.0.id()).is_ok_and(|pid| signal(pid, sig))
    }

    /// Waits up to `within` for the child to exit: whether it did
    /// ([`Child::wait`] then says how, at once).
    pub(crate) fn exits(&mut self, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        while Instant::now() < deadline {
            if self.0.try_wait().is_ok_and(|status| status.is_some()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.0.try_wait().is_ok_and(|status| status.is_some())
    }
}

impl Drop for Reaped {
    fn drop(&mut self) {
        // Not yet reaped, so its pid is still its own.
        if matches!(self.0.try_wait(), Ok(None)) {
            kill_tree_of(self.0.id());
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// [`Reaped`] for a child tokio spawned (a test that drives haest over
/// async pipes): its tree killed when it drops, while it is not yet
/// reaped. Spawned with `kill_on_drop`, tokio then reaps it.
pub(crate) struct ReapedAsync(pub(crate) tokio::process::Child);

impl Drop for ReapedAsync {
    fn drop(&mut self) {
        // tokio says its id until it has reaped it: its pid is its own.
        if let Some(pid) = self.0.id() {
            kill_tree_of(pid);
        }
    }
}

impl Deref for ReapedAsync {
    type Target = tokio::process::Child;

    fn deref(&self) -> &tokio::process::Child {
        &self.0
    }
}

impl DerefMut for ReapedAsync {
    fn deref_mut(&mut self) -> &mut tokio::process::Child {
        &mut self.0
    }
}

/// The child `pid`, not yet reaped, and every process under it, killed
/// ([`kill_tree`]).
fn kill_tree_of(pid: u32) {
    if let Some(root) = i32::try_from(pid).ok().and_then(Found::read) {
        kill_tree(root);
    }
}

impl Deref for Reaped {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for Reaped {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

/// A process as `ps` saw it when it was found: its pid, its parent's and
/// when it started. Once it ends, the system may give its pid to another
/// process, so it gets a signal only while `ps` still says the same parent
/// and start time ([`Found::signal`]). `ps` gives the start to the second:
/// a pid given out again within that second, to a child of the same
/// parent, passes as the same process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) pid: i32,
    pub(crate) ppid: i32,
    /// As `ps -o lstart` says it, to the second.
    pub(crate) started: String,
}

impl Found {
    /// The process that has `pid` now; None when none has (or there is no
    /// `ps`).
    pub(crate) fn read(pid: i32) -> Option<Self> {
        let out = Command::new("ps")
            .args(["-o", "ppid=,lstart=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let (ppid, started) = text.trim().split_once(char::is_whitespace)?;
        Some(Self {
            pid,
            ppid: ppid.parse().ok()?,
            started: started.trim().to_owned(),
        })
    }

    /// Whether its pid is still its own: the same parent, the same start.
    pub(crate) fn runs(&self) -> bool {
        Self::read(self.pid).is_some_and(|now| now == *self)
    }

    /// The same process as it is now (its pid, its start), under whatever
    /// parent: one whose parent ended without it is init's from then on,
    /// which [`runs`](Self::runs) no longer counts as it. None once it is
    /// gone.
    pub(crate) fn now(&self) -> Option<Self> {
        Self::read(self.pid).filter(|now| now.started == self.started)
    }

    /// `sig` to it, only while its pid is still its own: true when sent.
    /// What `ps` said and the signal are two steps, so a pid given out
    /// again between them would still get it. [`kill_tree`] shuts that
    /// for each process under the root: its parent is stopped first, and a
    /// stopped parent reaps no child, so frees no pid.
    pub(crate) fn signal(&self, sig: i32) -> bool {
        self.runs() && signal(self.pid, sig)
    }
}

/// A process a test found under haest (a tool it runs, an MCP server it
/// started): killed, with all under it, when the test ends if it still
/// runs, under haest or, once haest is gone, under init.
pub(crate) struct Watched(pub(crate) Found);

impl Drop for Watched {
    fn drop(&mut self) {
        if let Some(left) = self.0.now() {
            kill_tree(left);
        }
    }
}

/// The tool `haest` started that runs `command`, once it runs (30 s at
/// most).
pub(crate) fn tool_running(haest: &Reaped, command: &str) -> Watched {
    tool_running_under(i32::try_from(haest.id()).unwrap(), command)
}

/// [`tool_running`] for the haest whose pid is `parent` (one the test did
/// not spawn, as a background session).
pub(crate) fn tool_running_under(parent: i32, command: &str) -> Watched {
    let parent = parent.to_string();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let found = Command::new("pgrep")
            .args(["-P", &parent, "-f", command])
            .output()
            .unwrap();
        let pid = String::from_utf8_lossy(&found.stdout)
            .split_whitespace()
            .find_map(|p| p.parse().ok());
        if let Some(tool) = pid.and_then(Found::read) {
            return Watched(tool);
        }
        assert!(Instant::now() < deadline, "{command} never ran");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `root` and every process under it (its children, theirs, and so on, in
/// whatever process group), SIGKILLed. haest runs each tool in a process
/// group of its own and kills it on the way out; killed itself, it has no
/// way out, and a kill of haest alone would leave the tool running. Each
/// signal goes through [`Found::signal`], so a pid that is another
/// process's by then gets none.
pub(crate) fn kill_tree(root: Found) {
    let mut tree = vec![root];
    let mut read = 0;
    while let Some(parent) = tree.get(read) {
        let pid = parent.pid;
        // Stopped before its children are read: it starts no new one, and
        // reaps none, so a child's pid stays the child's until it is
        // killed.
        let stopped = parent.signal(libc::SIGSTOP);
        read += 1;
        if stopped {
            let found = children(pid).into_iter().filter_map(Found::read);
            tree.extend(found.filter(|child| child.ppid == pid));
        }
    }
    // Children before their parents: a parent killed first would leave
    // them init's, no longer the parent `ps` said, and so never killed.
    for process in tree.iter().rev() {
        process.signal(libc::SIGKILL);
    }
}

/// The processes whose parent is `pid` (none where `pgrep` is missing).
fn children(pid: i32) -> Vec<i32> {
    let Ok(out) = Command::new("pgrep")
        .args(["-P", &pid.to_string()])
        .output()
    else {
        return Vec::new();
    };
    let pids = String::from_utf8_lossy(&out.stdout);
    pids.split_whitespace()
        .filter_map(|p| p.parse().ok())
        .collect()
}

/// `sig` to `pid`: true when delivered. Only through [`Found::signal`] or
/// [`Reaped::signal`], which know the pid is still the process's.
#[expect(
    unsafe_code,
    reason = "std has no kill(2) for a process it did not spawn"
)]
fn signal(pid: i32, sig: i32) -> bool {
    // SAFETY: kill takes two integers and touches no memory.
    unsafe { libc::kill(pid, sig) == 0 }
}
