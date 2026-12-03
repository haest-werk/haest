//! A haest the tests start at a pseudo-terminal: killed with the tools it
//! runs (each in a process group of its own) and reaped, however the test
//! ends.

use std::{
    fs::File,
    os::fd::OwnedFd,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use crate::support::{FakeModel, Home, LOCAL_KEY, Reply};

/// A haest the test started.
pub(crate) struct Running {
    child: Child,
    /// Its tools when it was last signalled: a haest a signal killed leaves
    /// them to run on, no longer its children.
    tools: Vec<i32>,
}

impl Drop for Running {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            self.tools.extend(children(self.child.id()));
        }
        for &tool in &self.tools {
            signal(-tool, libc::SIGKILL);
            signal(tool, libc::SIGKILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Running {
    /// Waits up to `timeout` for it to exit: how it did, or None while it
    /// still runs.
    pub(crate) fn exited_within(&mut self, timeout: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return Some(status);
            }
            if Instant::now() > deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Its exit code once it exited, within `timeout`.
    pub(crate) fn code_within(&mut self, timeout: Duration) -> Option<i32> {
        self.exited_within(timeout).and_then(|s| s.code())
    }

    /// `sig` to it, its tools noted first.
    pub(crate) fn signal(&mut self, sig: i32) {
        self.tools.extend(children(self.child.id()));
        assert!(signal(i32::try_from(self.child.id()).unwrap(), sig));
    }

    /// A tool it started runs `command`.
    pub(crate) fn runs(&self, command: &str) -> bool {
        let found = Command::new("pgrep")
            .args(["-P", &self.child.id().to_string(), "-f", command])
            .output();
        found.is_ok_and(|o| o.status.success())
    }
}

/// The processes whose parent is `pid` (none where `pgrep` is missing).
fn children(pid: u32) -> Vec<i32> {
    let out = Command::new("pgrep")
        .args(["-P", &pid.to_string()])
        .output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
        .split_whitespace()
        .filter_map(|p| p.parse().ok())
        .collect()
}

/// `sig` to `pid` (a negative one: its process group): true when delivered.
#[expect(unsafe_code, reason = "std has no kill(2) but SIGKILL to a child")]
fn signal(pid: i32, sig: i32) -> bool {
    // SAFETY: kill takes two integers and touches no memory.
    unsafe { libc::kill(pid, sig) == 0 }
}

/// Where a haest's stdout and stderr go instead of the terminal.
#[derive(Default)]
pub(crate) struct Files {
    pub(crate) out: Option<File>,
    pub(crate) err: Option<File>,
}

/// `haest -m local:m <args>` in the real workspace with bash and `vars`:
/// stdin on the terminal `end`, stdout and stderr there too unless `files`
/// takes them. `end` is closed: the terminal's screen is whole once haest
/// and what it started are gone.
pub(crate) fn haest_on(
    home: &Home,
    args: &[&str],
    end: OwnedFd,
    vars: &[(&str, &str)],
    files: Files,
) -> Running {
    let model = ["-m", "local:m", "--workspace", "real", "--tools", "bash"];
    let on_the_terminal = || Stdio::from(end.try_clone().unwrap());
    let mut cmd = home.command(&[&model, args].concat());
    cmd.env(LOCAL_KEY.0, LOCAL_KEY.1)
        .envs(vars.iter().copied())
        .stdin(on_the_terminal())
        .stdout(files.out.map_or_else(on_the_terminal, Stdio::from))
        .stderr(files.err.map_or_else(on_the_terminal, Stdio::from));
    let child = cmd.spawn().unwrap();
    Running {
        child,
        tools: Vec::new(),
    }
}

/// A home whose model answers from `script`.
pub(crate) fn served(name: &str, script: impl IntoIterator<Item = Reply>) -> (Home, FakeModel) {
    let home = Home::new(name);
    let model = FakeModel::new(script);
    home.serve(&model);
    (home, model)
}
