//! `haest --job-wrapper <args>`: this binary as a durable job's wrapper,
//! which a durable run's detached job runs under (haest-workspace's
//! `run_job_wrapper`). Served first thing in `main`, before the command
//! line is parsed, the config, the runtime or the terminal, so the wrapper,
//! which lives as long as its job, holds little memory.
//!
//! A flag, not a word: the binary at this path may be another haest's by
//! the time a job starts (an upgrade, a downgrade). Every haest before the
//! job wrapper refuses an unknown flag (clap: exit 2, "unexpected
//! argument"), and one that serves it runs the job; a word would be read
//! as a prompt and run as a model's turn. No clap argument of this binary
//! may ever take it (`tests::clap_refuses_the_flag`).

use std::{ffi::OsString, path::PathBuf, process::ExitCode};

use haest::{
    runtime::RuntimeInputs,
    workspace::{JobWrapper, run_job_wrapper},
};

use crate::say::errln;

/// The flag a job wrapper is started with, first after the program.
const FLAG: &str = "--job-wrapper";

/// The wrapper's arguments, when this run is `haest --job-wrapper <args>`.
pub(crate) fn wrapper_args(
    mut argv: impl Iterator<Item = OsString>,
) -> Option<impl Iterator<Item = OsString>> {
    let _program = argv.next();
    argv.next().is_some_and(|a| a == FLAG).then_some(argv)
}

/// Runs this process as the job's wrapper; returns only when it could not.
pub(crate) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
    let why = run_job_wrapper(args);
    errln!("haest: {why}");
    ExitCode::from(2)
}

/// `inputs`, whose durable jobs detach under this binary's
/// `--job-wrapper`. A binary that cannot say where it is detaches no job:
/// its durable jobs run on pipes, as on a system that cannot find a job
/// again.
pub(crate) fn with_wrapper(inputs: RuntimeInputs) -> RuntimeInputs {
    let Some(exe) = this_binary() else {
        return inputs;
    };
    let wrapper = JobWrapper::new(exe).with_args([FLAG]);
    let world = inputs.world().clone().with_job_wrapper(wrapper);
    inputs.with_world(world)
}

/// This binary, by a path a job can start it by while this process runs.
/// On Linux `/proc/self/exe`, which a job's start opens in its own fork of
/// this process: the very binary that runs, even once an upgrade renamed
/// another over its path (`current_exe` would then name a path ending in
/// ` (deleted)`). Elsewhere its path, which after an upgrade starts the new
/// binary, whose wrapper takes this one's arguments (they only grow, each
/// new one with a default), and after a downgrade an older one, which
/// refuses the flag.
fn this_binary() -> Option<PathBuf> {
    if cfg!(target_os = "linux") {
        return Some("/proc/self/exe".into());
    }
    std::env::current_exe().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_a_first_argument_of_the_flag_runs_the_wrapper() {
        let wrapped = wrapper_args(args(&["haest", FLAG, "a", "b"]).into_iter());
        assert_eq!(
            wrapped.map(Iterator::collect::<Vec<_>>),
            Some(args(&["a", "b"]))
        );
        assert!(wrapper_args(args(&["haest", "-p", FLAG]).into_iter()).is_none());
        assert!(wrapper_args(args(&["haest", "__job", "a"]).into_iter()).is_none());
        assert!(wrapper_args(args(&["haest"]).into_iter()).is_none());
    }

    /// The flag never reaches clap from `main`; were it to, clap refuses
    /// it, as every haest before the wrapper does. This binary is the
    /// older one the next haest's jobs may meet at its path: none of its
    /// arguments may take the flag, or the word after it.
    #[test]
    fn clap_refuses_the_flag() {
        for argv in [
            args(&["haest", FLAG]),
            args(&["haest", FLAG, "/j/exit", "/j/lease", "3600", "echo hi"]),
            args(&["haest", "-p", FLAG, "echo hi"]),
        ] {
            let refused = crate::args::parse_from(argv.clone()).map(|_| ());
            assert_eq!(
                refused.map_err(|e| e.kind()),
                Err(clap::error::ErrorKind::UnknownArgument),
                "{argv:?}"
            );
        }
    }
}
