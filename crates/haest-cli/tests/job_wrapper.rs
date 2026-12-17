//! The `haest` binary as a durable job's wrapper, as a durable run starts
//! it: `haest --job-wrapper <args>`, served before the command line is
//! parsed.

use std::time::{Duration, Instant};

use haest::{
    core::{
        ChildEnv,
        testing::GroupGuard,
        workspace::{DetachedState, JobFiles, Workspace},
    },
    workspace::{JobWrapper, RealWorkspace},
};

/// How long a step may take on a loaded machine; each wait ends once it is
/// done.
const LATE: Duration = Duration::from_secs(30);

#[tokio::test]
async fn the_haest_binary_runs_a_detached_job_to_its_exit_code() {
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
    let wrapper = JobWrapper::new(env!("CARGO_BIN_EXE_haest")).with_args(["--job-wrapper"]);
    let ws =
        RealWorkspace::new(ChildEnv::new([("PATH".to_string(), path)])).with_job_wrapper(wrapper);
    let detach = ws.detach().expect("this system detaches jobs");
    let dir = tempfile::tempdir().unwrap();
    let files = JobFiles::new(dir.path().join("job"));
    let process = detach
        .start(
            "echo hi; exit 3",
            dir.path(),
            &files,
            Duration::from_secs(3600),
        )
        .await
        .unwrap();
    // Whatever is left of the job's group is killed as the test ends.
    let _group = GroupGuard::new(process.pid);
    let deadline = Instant::now() + LATE;
    let mut state = detach.state(&process, &files).await;
    while state == DetachedState::Running && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
        state = detach.state(&process, &files).await;
    }
    let out = detach.read(&files, 0, 64).await.unwrap();
    assert_eq!(
        (state, String::from_utf8_lossy(&out).as_ref()),
        (DetachedState::Exited(3), "hi\n")
    );
}
