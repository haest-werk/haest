//! [`end_children`] for real on the real workspace's commands, each test's
//! body in a copy of this test binary of its own: the call marks the whole
//! process ending for good, and would end what every other test runs
//! meanwhile.

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use haest_core::{
    ChildEnv,
    children::end_children,
    testing::in_a_copy,
    workspace::{DetachedState, ExecOptions, ExecResult, JobFiles, Workspace},
};
use tokio::task::JoinHandle;

use crate::RealWorkspace;

/// The real workspace with this test's PATH, so `sleep` is found; its jobs
/// detach under this test binary as their wrapper.
fn real() -> Arc<RealWorkspace> {
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
    let ws = RealWorkspace::new(ChildEnv::new([("PATH", path)]));
    Arc::new(ws.with_job_wrapper(crate::testing::own::wrapper()))
}

/// `command` run in `dir`, on a task of its own.
fn shell(ws: &Arc<RealWorkspace>, dir: &Path, command: &str) -> JoinHandle<ExecResult> {
    let (ws, command) = (ws.clone(), command.to_string());
    let opts = ExecOptions::new(dir, Duration::from_secs(60));
    tokio::spawn(async move { ws.shell(&command, opts).await })
}

/// Waits (10 s at most) until each of `files` is in `dir`.
async fn written(dir: &Path, files: &[&str]) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !files.iter().all(|f| dir.join(f).exists()) {
        assert!(Instant::now() < deadline, "never written: {files:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// SIGTERM first: a command that traps it ends its own way. One that
/// ignores it is killed once the grace is over, not before. From then on a
/// new child is killed as it starts.
#[test]
fn ending_sends_term_then_kill_once_the_grace_is_over() {
    if !in_a_copy("real::exec::tests::ending_sends_term_then_kill_once_the_grace_is_over") {
        return;
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, dir) = (real(), tmp.path());
        let heeds = "trap 'echo > termed; exit 3' TERM; echo > heeds; sleep 30 & wait";
        let heeds = shell(&ws, dir, heeds);
        let ignores = shell(&ws, dir, "trap '' TERM; echo > ignores; sleep 30");
        written(dir, &["heeds", "ignores"]).await;

        let grace = Duration::from_millis(500);
        let started = Instant::now();
        tokio::task::spawn_blocking(move || end_children(grace))
            .await
            .unwrap();
        let took = started.elapsed();

        let heeds = heeds.await.unwrap();
        assert_eq!(heeds.exit_code, 3, "{}", heeds.stderr);
        assert!(dir.join("termed").exists(), "its trap never ran");
        let ignores = ignores.await.unwrap();
        assert_eq!(ignores.exit_code, 128 + libc::SIGKILL, "{}", ignores.stderr);
        assert!(took >= grace, "killed before the grace was over: {took:?}");
        assert!(took < grace + Duration::from_secs(2), "took {took:?}");

        let late = ExecOptions::new(dir, Duration::from_secs(60));
        let late = ws.shell("sleep 30", late).await;
        assert_eq!(late.exit_code, 128 + libc::SIGKILL, "{}", late.stderr);
    });
}

/// A detached job (a durable run's) is meant to outlive the process: ending
/// the children leaves it running.
#[test]
fn ending_leaves_a_detached_job_running() {
    if !in_a_copy("real::exec::tests::ending_leaves_a_detached_job_running") {
        return;
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let Some(detach) = real().detach() else {
            return; // This system runs no detached job.
        };
        let files = JobFiles::new(tmp.path().join("job"));
        // Its watchdog ends it 5 s after the test, should the kill below
        // never run.
        let lease = Duration::from_secs(5);
        let job = detach
            .start("sleep 30", tmp.path(), &files, lease)
            .await
            .unwrap();
        tokio::task::spawn_blocking(|| end_children(Duration::from_millis(200)))
            .await
            .unwrap();
        let state = detach.state(&job, &files).await;
        assert!(detach.kill(&job, &files).await, "it was not running");
        assert_eq!(state, DetachedState::Running);
    });
}
