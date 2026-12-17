//! Nothing of a job outlives it: not when it is killed as it starts, nor
//! when its files are gone.
//!
//! The two kill tests bite only on macOS (and other systems where one
//! kill(2) of a group misses a child forked at that moment). On Linux,
//! whose fork shuts that race, they pass with or without `signal_group`'s
//! rounds: a green Linux run is no coverage of them. In a Linux container
//! whose PID 1 reaps nothing (Docker without `--init`), they fail for no
//! bug: a killed member orphaned there stays a zombie, which Linux counts
//! as one of the group.

use haest_core::testing::GroupGuard;

use super::*;

/// Waits up to [`LATE`] until no member of `group` is there (each member's
/// parent reaps it meanwhile: the job's wrapper is reaped by this runtime).
async fn gone_whole(group: &GroupGuard) -> bool {
    let deadline = Instant::now() + LATE;
    while group.runs() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    !group.runs()
}

/// The way jobs leaked: killed as they started. In its first milliseconds
/// the wrapper forks the job's command (under the bash wrapper this was
/// replaced by, a kill that missed the pipe's reader as it was forked left
/// it waiting on the pipe for good, its wrapper and watchdog gone). Each
/// try kills a little later (0 to 19 ms after the start returns), across
/// that fork. A miss is
/// rare per try, so it tries many times; still, it can pass on a tree
/// without the rounds (it cannot fail on one with them). The test below,
/// whose job forks without pause, makes the miss likely.
#[tokio::test]
async fn a_job_killed_as_it_starts_leaves_nothing_of_it() {
    for n in 0..100 {
        let job = start(RUNS_ON, HOUR).await;
        tokio::time::sleep(Duration::from_millis(n % 20)).await;
        assert!(detach().kill(&job.process, &job.files).await);
        assert!(
            gone_whole(&job.group).await,
            "try {n}: some of the job runs on"
        );
    }
}

/// The same race, made likely: the job's command forks without pause, so
/// most kills land on a fork.
#[tokio::test]
async fn a_kill_of_a_job_that_forks_as_it_is_killed_leaves_nothing_of_it() {
    for n in 0..20 {
        let job = start("echo $$ > forking; while :; do sleep 600 & done", HOUR).await;
        pid_in(job.files.dir().parent().unwrap(), "forking").await;
        assert!(detach().kill(&job.process, &job.files).await);
        assert!(
            gone_whole(&job.group).await,
            "try {n}: some of the job runs on"
        );
    }
}

/// A characterization, never red: a job whose files went with its test's
/// temp dir. Its lease reads as nothing from then on, which counts as
/// unchanged, so the watchdog ends the job once the lease's time is over.
#[tokio::test]
async fn a_job_whose_files_are_deleted_ends_once_its_lease_runs_out() {
    let job = start(RUNS_ON, Duration::from_secs(1)).await;
    std::fs::remove_dir_all(job.files.dir().parent().unwrap()).unwrap();
    assert!(
        gone_whole(&job.group).await,
        "the job runs on without its files"
    );
}
