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
    assert_eq!(Job::parse(&job().to_args()).unwrap(), job());
    assert_eq!(job().lock(), PathBuf::from("/j/cuts.lock"));
    let ends = args::Ends::of(&job().to_args()).unwrap();
    assert_eq!((ends.exit, ends.output), (job().exit, job().output));
}

/// A newer haest's wrapper may take more: an older haest's arguments are
/// its first ones, and more than it knows are left alone.
#[test]
fn arguments_past_the_known_ones_are_left_alone() {
    let mut args = job().to_args();
    args.push("from a newer haest".into());
    assert_eq!(Job::parse(&args).unwrap(), job());
}

#[test]
fn too_few_arguments_or_a_word_for_a_number_is_refused() {
    let mut args = job().to_args();
    args.pop();
    assert!(matches!(
        Job::parse(&args),
        Err(JobWrapperError(Refusal::Arguments {
            expected: 9,
            got: 8
        }))
    ));
    let mut args = job().to_args();
    args[5] = "lots".into();
    assert!(matches!(
        Job::parse(&args),
        Err(JobWrapperError(Refusal::Number { name: "cap", .. }))
    ));
}

/// Run by hand, it refuses before it touches anything: no arguments, or a
/// process that does not lead its own group (this test's runner's).
#[test]
fn the_wrapper_refuses_what_is_not_a_job_of_its_own_group() {
    assert!(matches!(
        run_job_wrapper(Vec::new()),
        JobWrapperError(Refusal::Arguments { got: 0, .. })
    ));
    if !sys::leads_its_group() {
        assert!(matches!(
            run_job_wrapper(job().to_args()),
            JobWrapperError(Refusal::NotGroupLeader)
        ));
    }
}

/// A refusal whose job's files can be named leaves the job an end, as a
/// command bash cannot run (126), and says why in its output: its stderr
/// is the detach's /dev/null.
#[test]
fn a_refused_job_ends_126_and_says_why_in_its_output() {
    let dir = tempfile::tempdir().unwrap();
    let job = Job {
        exit: dir.path().join("exit"),
        output: dir.path().join("output"),
        ..job()
    };
    let mut args = job.to_args();
    args.pop();
    let why = run_job_wrapper(args);
    assert_eq!(std::fs::read_to_string(&job.exit).unwrap(), "126\n");
    assert_eq!(
        std::fs::read_to_string(&job.output).unwrap(),
        format!("haest: {why}\n")
    );
    // A second refusal says why again, and leaves the first end.
    let mut args = job.to_args();
    args[2] = "an hour".into();
    let why = run_job_wrapper(args);
    assert_eq!(std::fs::read_to_string(&job.exit).unwrap(), "126\n");
    assert!(
        std::fs::read_to_string(&job.output)
            .unwrap()
            .ends_with(&format!("haest: {why}\n"))
    );
}

/// Too few arguments to name the output file: nothing is written.
#[test]
fn a_refusal_that_names_no_output_file_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let exit = dir.path().join("exit");
    let _ = run_job_wrapper([exit.clone().into_os_string()]);
    assert!(!exit.exists());
}

#[test]
fn the_end_written_first_stands() {
    let dir = tempfile::tempdir().unwrap();
    let exit = dir.path().join("exit");
    end::write_end(&exit, "expired");
    end::write_end(&exit, "0");
    assert_eq!(std::fs::read_to_string(&exit).unwrap(), "expired\n");
}

/// The lock is taken at once when it is free, and waited for while it is
/// held: here as long as it takes, the test's `wait` let go of it.
#[test]
fn the_end_takes_the_cut_lock_once_it_is_let_go() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("cuts.lock");
    assert!(end::take_lock(&lock, 0, || {}), "a free lock was not taken");
    let mut waits = 0;
    let took = end::take_lock(&lock, u32::MAX, || {
        waits += 1;
        if waits == 3 {
            std::fs::remove_dir(&lock).unwrap();
        }
    });
    assert_eq!((took, waits), (true, 3));
    assert!(lock.exists());
}

/// Held by another for all its tries, the end goes on without the lock.
#[test]
fn the_ends_tries_at_a_held_lock_run_out() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("cuts.lock");
    std::fs::create_dir(&lock).unwrap();
    let mut waits = 0;
    assert!(!end::take_lock(&lock, 2, || waits += 1));
    assert_eq!(waits, 2);
}

#[test]
fn an_exit_code_is_bashs() {
    assert_eq!(code_of(ExitStatus::from_raw(3 << 8)), 3);
    assert_eq!(code_of(ExitStatus::from_raw(libc::SIGKILL)), 128 + 9);
}
