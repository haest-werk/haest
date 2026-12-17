//! For the tests of a crate that starts durable jobs over the real
//! workspace: the test binary itself as the job wrapper. Not part of the
//! API and not covered by semver, like every `testing` module in haest:
//! for `dev-dependencies` only. A test binary has
//! no `main` of its own to serve `run_job_wrapper` from, so the wrapper is
//! the test binary running one test of its own, which serves it.
//!
//! ```no_run
//! use haest_core::ChildEnv;
//! use haest_workspace::{RealWorkspace, testing};
//!
//! /// Its whole path in the test binary.
//! const WRAPPER: &str = "tests::job_wrapper";
//!
//! #[test]
//! fn job_wrapper() {
//!     testing::serve_job_wrapper(WRAPPER);
//! }
//!
//! # fn main() {
//! let ws = RealWorkspace::new(ChildEnv::default()).with_job_wrapper(testing::job_wrapper(WRAPPER));
//! # let _ = ws;
//! # }
//! ```

use std::ffi::OsString;

use crate::{JobWrapper, run_job_wrapper};

/// Follows the test's name in a wrapper's arguments: the test serves the
/// wrapper only when its binary was started as one.
const MARK: &str = "haest-job-wrapper";

/// This test binary as the job wrapper: it runs the test `entry` (its
/// whole path, as `--exact` takes it), which calls [`serve_job_wrapper`].
///
/// # Panics
///
/// If this process cannot say where its binary is.
#[must_use]
pub fn job_wrapper(entry: &str) -> JobWrapper {
    let exe = std::env::current_exe().expect("a test binary knows its own path");
    JobWrapper::new(exe).with_args([
        "--exact",
        "--nocapture",
        "--test-threads=1",
        "--",
        entry,
        MARK,
    ])
}

/// The body of the test `entry`: run as a job wrapper ([`job_wrapper`]),
/// this process becomes the wrapper and does not return; run as a test, it
/// returns at once.
///
/// # Panics
///
/// When it was started as a wrapper and could not run the job.
pub fn serve_job_wrapper(entry: &str) {
    let args: Vec<OsString> = std::env::args_os().collect();
    let Some(at) = args.windows(2).position(|w| w[0] == entry && w[1] == MARK) else {
        return;
    };
    let why = run_job_wrapper(args.into_iter().skip(at + 2));
    panic!("the job wrapper did not run: {why}");
}

/// This crate's own test binary as the job wrapper.
#[cfg(test)]
pub(crate) mod own {
    /// [`job_wrapper`]'s whole path in this crate's test binary.
    const ENTRY: &str = "testing::own::job_wrapper";

    /// Run as a job's wrapper ([`wrapper`]), this test binary serves it here.
    #[test]
    fn job_wrapper() {
        super::serve_job_wrapper(ENTRY);
    }

    /// This test binary as the job wrapper.
    pub(crate) fn wrapper() -> crate::JobWrapper {
        super::job_wrapper(ENTRY)
    }
}
