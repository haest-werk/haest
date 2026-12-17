//! `haest __job <args>`: this binary as a durable job's wrapper, which a
//! durable run's detached job runs under (haest-workspace's
//! `run_job_wrapper`). Hidden: not in `--help`, and served first thing in
//! `main`, before the config, the runtime or the terminal, so the wrapper,
//! which lives as long as its job, holds little memory.

use std::{ffi::OsString, path::PathBuf, process::ExitCode};

use haest::{
    runtime::RuntimeInputs,
    workspace::{JobWrapper, run_job_wrapper},
};

use crate::say::errln;

/// The subcommand a job wrapper is started as.
const SUBCOMMAND: &str = "__job";

/// The wrapper's arguments, when this run is `haest __job <args>`.
pub(crate) fn wrapper_args(
    mut argv: impl Iterator<Item = OsString>,
) -> Option<impl Iterator<Item = OsString>> {
    let _program = argv.next();
    argv.next().is_some_and(|a| a == SUBCOMMAND).then_some(argv)
}

/// Runs this process as the job's wrapper; returns only when it could not.
pub(crate) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
    let why = run_job_wrapper(args);
    errln!("haest: {why}");
    ExitCode::from(2)
}

/// `inputs`, whose durable jobs detach under this binary's `__job`. A
/// binary that cannot say where it is detaches no job: its durable jobs
/// run on pipes, as on a system that cannot find a job again.
pub(crate) fn with_wrapper(inputs: RuntimeInputs) -> RuntimeInputs {
    let Some(exe) = this_binary() else {
        return inputs;
    };
    let wrapper = JobWrapper::new(exe).with_args([SUBCOMMAND]);
    let world = inputs.world().clone().with_job_wrapper(wrapper);
    inputs.with_world(world)
}

/// This binary, by a path a job can start it by while this process runs.
/// On Linux `/proc/self/exe`, which a job's start opens in its own fork of
/// this process: the very binary that runs, even once an upgrade renamed
/// another over its path (`current_exe` would then name a path ending in
/// ` (deleted)`). Elsewhere its path, which after an upgrade starts the new
/// binary, whose wrapper takes this one's arguments (they only grow).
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
    fn only_a_first_argument_of_job_runs_the_wrapper() {
        let wrapped = wrapper_args(args(&["haest", "__job", "a", "b"]).into_iter());
        assert_eq!(
            wrapped.map(Iterator::collect::<Vec<_>>),
            Some(args(&["a", "b"]))
        );
        assert!(wrapper_args(args(&["haest", "-p", "__job"]).into_iter()).is_none());
        assert!(wrapper_args(args(&["haest"]).into_iter()).is_none());
    }
}
