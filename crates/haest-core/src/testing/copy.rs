//! A test whose body changes its whole process for good, run in a copy of
//! its test binary of its own.

use std::{os::unix::process::CommandExt, process::Command};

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
