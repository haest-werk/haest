//! Detached jobs for real: each test kills, at its end, only the process
//! groups of the jobs it started, and only while each is still the same
//! process.

use std::time::Instant;

use haest_core::ChildEnv;

use super::*;

/// The environment a job gets: the test's own PATH, so `sleep` is found.
fn env() -> ChildEnv {
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
    ChildEnv::new([("PATH".to_string(), path)])
}

fn detach() -> RealDetach {
    RealDetach { env: env() }
}

/// A job this test started: killed (its whole group) when the test ends,
/// passed or not, while it is still the same process.
struct Started {
    process: DetachedProcess,
    files: JobFiles,
    _dir: tempfile::TempDir,
}

impl Drop for Started {
    fn drop(&mut self) {
        if process::started(self.process.pid).as_deref() == Some(self.process.started.as_str()) {
            exec::kill_group(self.process.pid);
        }
    }
}

async fn start(command: &str, lease: Duration) -> Started {
    let dir = tempfile::tempdir().unwrap();
    let files = JobFiles::new(dir.path().join("job"));
    let process = detach()
        .start(command, dir.path(), &files, lease)
        .await
        .unwrap();
    Started {
        process,
        files,
        _dir: dir,
    }
}

/// The job's state once it is not running, polled for at most `within`.
async fn end_of(job: &Started, within: Duration) -> DetachedState {
    let deadline = Instant::now() + within;
    loop {
        let state = detach().state(&job.process, &job.files).await;
        if state != DetachedState::Running || Instant::now() > deadline {
            return state;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Whether a process `pid` is there at all (any process, ours or not).
fn alive(pid: i32) -> bool {
    process::started(u32::try_from(pid).unwrap()).is_some()
}

/// Waits up to two seconds for `pid` to be gone.
async fn gone(pid: i32) -> bool {
    for _ in 0..80 {
        if !alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    false
}

/// The pid a job's command wrote to `name` in its cwd.
async fn pid_in(dir: &Path, name: &str) -> i32 {
    for _ in 0..200 {
        if let Ok(text) = std::fs::read_to_string(dir.join(name))
            && let Ok(pid) = text.trim().parse()
        {
            return pid;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{name} was never written");
}

const HOUR: Duration = Duration::from_secs(3600);

#[tokio::test]
async fn a_job_prints_to_its_file_and_leaves_its_exit_code() {
    let job = start("echo hi; sleep 0.2; echo oops >&2; exit 3", HOUR).await;
    assert_eq!(
        detach().state(&job.process, &job.files).await,
        DetachedState::Running
    );
    assert_eq!(
        end_of(&job, Duration::from_secs(10)).await,
        DetachedState::Exited(3)
    );
    let all = detach().read(&job.files, 0, 1024).await.unwrap();
    assert_eq!(String::from_utf8(all).unwrap(), "hi\noops\n");
    assert_eq!(detach().size(&job.files).await.unwrap(), 8);
    let rest = detach().read(&job.files, 3, 1024).await.unwrap();
    assert_eq!(rest, b"oops\n", "read from an offset");
    assert!(detach().read(&job.files, 8, 1024).await.unwrap().is_empty());
    assert!(
        !detach().kill(&job.process, &job.files).await,
        "an ended job is not killed"
    );
    detach().remove(&job.files).await.unwrap();
    assert!(!job.files.dir().exists());
    detach().remove(&job.files).await.unwrap();
    assert_eq!(
        detach().size(&job.files).await.unwrap(),
        0,
        "no file, no size"
    );
}

#[tokio::test]
async fn what_a_job_left_running_ends_with_it() {
    let job = start("sleep 30 & echo $! > leftover; exit 0", HOUR).await;
    let leftover = pid_in(job.files.dir().parent().unwrap(), "leftover").await;
    assert_eq!(
        end_of(&job, Duration::from_secs(10)).await,
        DetachedState::Exited(0)
    );
    assert!(gone(leftover).await, "the job's sleep runs on");
}

#[tokio::test]
async fn a_kill_takes_the_jobs_whole_group_and_says_so() {
    let job = start("sleep 30 & echo $! > child; wait", HOUR).await;
    let child = pid_in(job.files.dir().parent().unwrap(), "child").await;
    assert!(detach().kill(&job.process, &job.files).await);
    assert!(
        !alive(job.process.pid as i32),
        "the kill returned before the job's shell was gone"
    );
    assert!(gone(child).await, "the job's child runs on");
    assert_eq!(
        detach().state(&job.process, &job.files).await,
        DetachedState::Killed
    );
}

#[tokio::test]
async fn a_job_started_where_another_ended_is_not_taken_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let files = JobFiles::new(dir.path().join("job"));
    std::fs::create_dir_all(files.dir()).unwrap();
    std::fs::write(files.exit(), "killed\n").unwrap();
    std::fs::write(files.output(), "old output\n").unwrap();
    let process = detach()
        .start("sleep 30", dir.path(), &files, HOUR)
        .await
        .unwrap();
    let job = Started {
        process,
        files,
        _dir: dir,
    };
    assert_eq!(
        detach().state(&job.process, &job.files).await,
        DetachedState::Running,
        "the old job's end is not this one's"
    );
    assert!(detach().read(&job.files, 0, 64).await.unwrap().is_empty());
    assert!(detach().kill(&job.process, &job.files).await);
}

#[tokio::test]
async fn a_process_with_the_jobs_pid_and_another_start_is_never_signalled() {
    let job = start("sleep 30", HOUR).await;
    let stranger = DetachedProcess::new(job.process.pid, "another start");
    assert_eq!(
        detach().state(&stranger, &job.files).await,
        DetachedState::Unknown,
        "not the same process, and no exit file"
    );
    assert!(!detach().kill(&stranger, &job.files).await);
    assert!(alive(job.process.pid as i32), "the process was signalled");
    assert!(
        !job.files.exit().exists(),
        "a refused kill writes no exit file"
    );
}

#[tokio::test]
async fn a_job_whose_lease_nobody_renews_kills_itself() {
    // A 2 s lease, renewed for 3 s: it runs on; then left alone, it ends.
    let job = start("sleep 60", Duration::from_secs(2)).await;
    for _ in 0..6 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        detach().hold(&job.files).await.unwrap();
    }
    assert_eq!(
        detach().state(&job.process, &job.files).await,
        DetachedState::Running,
        "a renewed lease keeps it"
    );
    assert_eq!(
        end_of(&job, Duration::from_secs(15)).await,
        DetachedState::Expired
    );
    assert!(gone(job.process.pid as i32).await);
}

#[tokio::test]
async fn a_job_survives_the_death_of_what_started_it() {
    // The job outlives the call that started it: dropping everything of
    // this process's (the spawn's child handle is already let go) leaves
    // it running, and a later look finds it by its identity alone.
    let job = start("sleep 0.5; echo done", HOUR).await;
    let found = DetachedProcess::new(job.process.pid, job.process.started.clone());
    assert_eq!(
        detach().state(&found, &job.files).await,
        DetachedState::Running
    );
    assert_eq!(
        end_of(&job, Duration::from_secs(10)).await,
        DetachedState::Exited(0)
    );
    assert_eq!(detach().read(&job.files, 0, 64).await.unwrap(), b"done\n");
}

#[test]
fn the_real_workspace_detaches_only_where_the_system_says_when_a_process_started() {
    use haest_core::workspace::Workspace;

    let ws = crate::RealWorkspace::new(env());
    let knows = cfg!(any(target_os = "macos", target_os = "linux"));
    assert_eq!(ws.detach().is_some(), knows);
}
