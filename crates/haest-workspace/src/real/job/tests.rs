//! The wrapper's arguments and its end, without a job. A real job under
//! the wrapper is the detach's tests'.

use std::os::unix::process::ExitStatusExt;

use super::*;

fn job() -> Job {
    Job {
        exit: "/j/exit".into(),
        lease: "/j/lease".into(),
        lease_looks: 3600,
        command: OsString::from("echo hi; exit 3"),
        output: "/j/output".into(),
        cap: 64,
        cuts: "/j/cuts".into(),
        lock_tries: 40,
        bash: "/bin/bash".into(),
    }
}

#[test]
fn the_wrapper_takes_back_the_arguments_the_detach_gives_it() {
    assert_eq!(Job::parse(job().to_args()).unwrap(), job());
    assert_eq!(job().lock(), PathBuf::from("/j/cuts.lock"));
}

/// A newer haest's wrapper may take more: an older haest's arguments are
/// its first ones, and more than it knows are left alone.
#[test]
fn arguments_past_the_known_ones_are_left_alone() {
    let mut args = job().to_args();
    args.push("from a newer haest".into());
    assert_eq!(Job::parse(args).unwrap(), job());
}

#[test]
fn too_few_arguments_or_a_word_for_a_number_is_refused() {
    let mut args = job().to_args();
    args.pop();
    assert!(matches!(
        Job::parse(args),
        Err(JobWrapperError::Arguments {
            expected: 9,
            got: 8
        })
    ));
    let mut args = job().to_args();
    args[5] = "lots".into();
    assert!(matches!(
        Job::parse(args),
        Err(JobWrapperError::Number { name: "cap", .. })
    ));
}

/// Run by hand, it refuses before it touches anything: no arguments, or a
/// process that does not lead its own group (this test's runner's).
#[test]
fn the_wrapper_refuses_what_is_not_a_job_of_its_own_group() {
    assert!(matches!(
        run_job_wrapper(Vec::new()),
        JobWrapperError::Arguments { got: 0, .. }
    ));
    if !sys::leads_its_group() {
        assert!(matches!(
            run_job_wrapper(job().to_args()),
            JobWrapperError::NotGroupLeader
        ));
    }
}

#[test]
fn the_end_written_first_stands() {
    let dir = tempfile::tempdir().unwrap();
    let exit = dir.path().join("exit");
    end::write_end(&exit, "expired");
    end::write_end(&exit, "0");
    assert_eq!(std::fs::read_to_string(&exit).unwrap(), "expired\n");
}

/// The end waits for a cut under way only so long: held by another for
/// all its tries, it goes on without the lock.
#[test]
fn the_ends_tries_at_a_held_lock_run_out() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("cuts.lock");
    end::take_lock(&lock, 0);
    assert!(lock.exists(), "a free lock was not taken");
    end::take_lock(&lock, 2);
    assert!(lock.exists());
}

#[test]
fn an_exit_code_is_bashs() {
    assert_eq!(code_of(ExitStatus::from_raw(3 << 8)), 3);
    assert_eq!(code_of(ExitStatus::from_raw(libc::SIGKILL)), 128 + 9);
}
