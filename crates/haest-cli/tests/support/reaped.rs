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
}

impl Drop for Reaped {
    fn drop(&mut self) {
        // Not yet reaped, so its pid is still its own.
        if matches!(self.0.try_wait(), Ok(None))
            && let Ok(pid) = i32::try_from(self.0.id())
        {
            kill_tree(pid);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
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

/// `pid` and every process under it (its children, theirs, and so on, in
/// whatever process group), SIGKILLed. haest runs each tool in a process
/// group of its own and kills it on the way out; killed itself, it has no
/// way out, and a kill of haest alone would leave the tool running.
pub(crate) fn kill_tree(pid: i32) {
    let mut tree = vec![pid];
    let mut read = 0;
    while let Some(&parent) = tree.get(read) {
        // Stopped before its children are read: it starts no new one, and
        // reaps none, so no pid read here is another process's by the
        // time it is killed.
        signal(parent, libc::SIGSTOP);
        tree.extend(children(parent));
        read += 1;
    }
    for pid in tree {
        signal(pid, libc::SIGKILL);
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

/// `sig` to `pid` (0: only whether it exists): true when delivered.
#[expect(
    unsafe_code,
    reason = "std has no kill(2) for a process it did not spawn"
)]
pub(crate) fn signal(pid: i32, sig: i32) -> bool {
    // SAFETY: kill takes two integers and touches no memory.
    unsafe { libc::kill(pid, sig) == 0 }
}
