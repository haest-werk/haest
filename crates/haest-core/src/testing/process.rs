//! Processes in tests: a test whose body changes its whole process for
//! good, run in a copy of its test binary of its own ([`in_a_copy`]), and
//! a process group a test started, none of it left once the test ends
//! ([`GroupGuard`]).

use std::{os::unix::process::CommandExt, process::Command};

use crate::children::kill::{group_of, kill, rounds};

/// Set in the copy that runs a test's body.
const COPY: &str = "HAEST_TEST_IN_A_COPY";

/// Whether this process is the copy that runs the test's body: else test
/// `name` (its whole path in the test binary) runs in a copy of this test
/// binary, in a process group of its own, and must pass there. For a body
/// that changes the whole process for good, such as
/// [`end_children`](crate::children::end_children), which marks it ending,
/// or one that signals its own process group: the other tests of the
/// binary run beside it, and the test runner is out of reach.
///
/// ```no_run
/// # fn main() {}
/// #[test]
/// fn ends_every_child() {
///     if !haest_core::testing::in_a_copy("tests::ends_every_child") {
///         return;
///     }
///     // The body, in the copy only.
/// }
/// ```
///
/// # Panics
///
/// When the copy cannot start, fails, or runs no test by that name.
pub fn in_a_copy(name: &str) -> bool {
    if std::env::var_os(COPY).is_some() {
        return true;
    }
    let exe = std::env::current_exe().expect("a test binary knows its own path");
    let out = Command::new(exe)
        .args([name, "--exact", "--nocapture"])
        .env(COPY, "1")
        .process_group(0)
        .output()
        .expect("the test binary starts again");
    let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{name} failed in its copy:\n{said}");
    assert!(said.contains("1 passed"), "{name} did not run:\n{said}");
    false
}

/// A process group a test started, its leader's pid the group's id. When
/// this drops, whatever of the group still runs gets SIGKILL, round after
/// round until none of it runs (a second at most; one kill on Linux), so a
/// test that fails, or a kill under test that missed a member, leaves none
/// of it behind.
///
/// Only the group is ever signalled, never a lone pid: a group's id is not
/// given to another process while the group has a member, and once it has
/// none the kill fails and the rounds stop. So it holds even once the
/// leader is gone and reaped.
#[derive(Debug)]
pub struct GroupGuard(libc::pid_t);

impl GroupGuard {
    /// The group `leader` (a child's pid) leads.
    ///
    /// # Panics
    ///
    /// If `leader` is 0 or 1 (kill(2) would take them as the caller's own
    /// group, or every process), or no pid.
    #[must_use]
    pub fn new(leader: u32) -> Self {
        Self(group_of(leader).expect("a child's pid, never 0 or 1"))
    }

    /// Whether a member of the group is still there: on macOS one that
    /// runs, on Linux a zombie its parent has not reaped yet too.
    #[must_use]
    pub fn runs(&self) -> bool {
        kill(-self.0, 0)
    }
}

impl Drop for GroupGuard {
    fn drop(&mut self) {
        if kill(-self.0, libc::SIGKILL) {
            rounds(vec![self.0]);
        }
    }
}
