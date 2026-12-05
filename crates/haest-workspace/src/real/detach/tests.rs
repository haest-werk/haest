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
    RealDetach {
        env: env(),
        cap: OUTPUT_CAP,
        tool_dirs: TOOL_DIRS.to_string(),
    }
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
            signal_group(self.process.pid, libc::SIGKILL);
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

/// How long a test waits for what a job does: each wait ends as soon as
/// that is done. A job takes this long only when it is wrong. On a loaded
/// machine one is late, by seconds: every step of a job is a process to
/// start (the wrapper, its watchdog, the pipe's `cat`, the command).
const LATE: Duration = Duration::from_secs(60);

/// The job's state once it is not running, waited for up to [`LATE`].
async fn end_of(job: &Started) -> DetachedState {
    let deadline = Instant::now() + LATE;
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

/// Waits up to [`LATE`] for `pid` to be gone.
async fn gone(pid: i32) -> bool {
    let deadline = Instant::now() + LATE;
    while Instant::now() < deadline {
        if !alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    !alive(pid)
}

/// The pid a job's command wrote to `name` in its cwd, waited for up to
/// [`LATE`].
async fn pid_in(dir: &Path, name: &str) -> i32 {
    let deadline = Instant::now() + LATE;
    while Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(dir.join(name))
            && let Ok(pid) = text.trim().parse()
        {
            return pid;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{name} was never written");
}

/// A job's lease, renewed as a durable run renews it until dropped: a job
/// of a short lease that a loaded machine starts late is not ended by its
/// lease before the test has seen its command run. Once dropped, the lease
/// runs out.
struct Held(tokio::task::JoinHandle<()>);

impl Held {
    fn of(job: &Started) -> Self {
        let files = job.files.clone();
        Self(tokio::spawn(async move {
            loop {
                let _ = detach().hold(&files).await;
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.0.abort();
    }
}

const HOUR: Duration = Duration::from_secs(3600);

#[tokio::test]
async fn a_job_prints_to_its_file_and_leaves_its_exit_code() {
    let job = start("echo hi; sleep 0.2; echo oops >&2; exit 3", HOUR).await;
    assert_eq!(
        detach().state(&job.process, &job.files).await,
        DetachedState::Running
    );
    assert_eq!(end_of(&job).await, DetachedState::Exited(3));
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
    assert_eq!(end_of(&job).await, DetachedState::Exited(0));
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
    assert_eq!(end_of(&job).await, DetachedState::Expired);
    assert!(gone(job.process.pid as i32).await);
}

#[tokio::test]
async fn a_job_is_found_again_by_its_process_alone() {
    // A later look finds the job by its identity alone (its pid and start),
    // as a process that took it over from its records does.
    let job = start("sleep 0.5; echo done", HOUR).await;
    let found = DetachedProcess::new(job.process.pid, job.process.started.clone());
    assert_eq!(
        detach().state(&found, &job.files).await,
        DetachedState::Running
    );
    assert_eq!(end_of(&job).await, DetachedState::Exited(0));
    assert_eq!(detach().read(&job.files, 0, 64).await.unwrap(), b"done\n");
}

#[test]
fn the_real_workspace_detaches_only_where_the_system_says_when_a_process_started() {
    use haest_core::workspace::Workspace;

    let ws = crate::RealWorkspace::new(env());
    let knows = process::started(std::process::id()).is_some();
    assert_eq!(ws.detach().is_some(), knows);
    assert_eq!(
        knows,
        cfg!(any(target_os = "macos", target_os = "linux")),
        "this system says when a process started"
    );
}

/// Where the child process of
/// `a_job_outlives_the_process_that_started_it_killed_for_real` starts its
/// job (unset: the helper test does nothing).
const STARTER_DIR: &str = "HAEST_TEST_DETACH_STARTER_DIR";

/// Run in a child process of its own by
/// `a_job_outlives_the_process_that_started_it_killed_for_real`: start a
/// job, say which on stdout, and wait to be killed. Run on its own (no
/// `STARTER_DIR`), it does nothing.
#[tokio::test]
async fn in_a_child_a_job_is_started_and_its_starter_waits_to_be_killed() {
    let Ok(dir) = std::env::var(STARTER_DIR) else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let files = JobFiles::new(dir.join("job"));
    let command = "echo $$ > cmd; sleep 30";
    let process = detach().start(command, &dir, &files, HOUR).await.unwrap();
    println!("STARTED {} {}", process.pid, process.started);
    tokio::time::sleep(Duration::from_secs(60)).await;
}

/// A child process of this test's, killed when the test ends.
struct Child(std::process::Child);

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn a_job_outlives_the_process_that_started_it_killed_for_real() {
    use std::io::BufRead;

    let dir = tempfile::tempdir().unwrap();
    let starter = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "real::detach::tests::in_a_child_a_job_is_started_and_its_starter_waits_to_be_killed",
            "--nocapture",
        ])
        .env(STARTER_DIR, dir.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut starter = Child(starter);
    let out = starter.0.stdout.take().unwrap();
    let said = std::io::BufReader::new(out)
        .lines()
        .map_while(Result::ok)
        .find_map(|l| l.strip_prefix("STARTED ").map(str::to_string))
        .expect("the starter never said which job it started");
    let (pid, started) = said.split_once(' ').unwrap();
    let job = Started {
        process: DetachedProcess::new(pid.parse().unwrap(), started),
        files: JobFiles::new(dir.path().join("job")),
        _dir: dir,
    };
    let starter_pid = starter.0.id();
    starter.0.kill().unwrap();
    starter.0.wait().unwrap();
    assert!(
        !alive(i32::try_from(starter_pid).unwrap()),
        "the starter lives"
    );

    let cmd = pid_in(job.files.dir().parent().unwrap(), "cmd").await;
    assert!(alive(cmd), "the job's command died with its starter");
    assert_eq!(
        detach().state(&job.process, &job.files).await,
        DetachedState::Running
    );
    assert!(detach().kill(&job.process, &job.files).await);
    assert!(gone(cmd).await);
}

#[tokio::test]
async fn a_sigterm_to_the_jobs_group_leaves_its_watchdog() {
    let job = start(
        "trap '' TERM; echo $$ > cmd; sleep 30",
        Duration::from_secs(2),
    )
    .await;
    // Held until the command runs and has the TERM: the TERM reaches a job
    // its lease has not ended yet.
    let held = Held::of(&job);
    let cmd = pid_in(job.files.dir().parent().unwrap(), "cmd").await;
    signal_group(job.process.pid, libc::SIGTERM);
    drop(held);
    // With no watchdog, the command would run on to its `sleep`'s end.
    let state = end_of(&job).await;
    let runs_on = !gone(cmd).await;
    signal_group(job.process.pid, libc::SIGKILL);
    assert_eq!(
        (runs_on, state),
        (false, DetachedState::Expired),
        "after its lease: (the command runs on, the job stands as)"
    );
}

#[tokio::test]
async fn a_command_that_signals_its_own_group_still_leaves_an_end() {
    let job = start("trap 'kill 0' EXIT; echo work; exit 5", HOUR).await;
    let end = end_of(&job).await;
    assert!(
        matches!(end, DetachedState::Exited(_)),
        "how it ended is not known: {end:?}"
    );
    let out = detach().read(&job.files, 0, 400).await.unwrap();
    assert_eq!(out, b"work\n", "only what the command printed");
}

#[tokio::test]
async fn a_job_that_writes_to_dev_stderr_keeps_its_output() {
    let job = start(
        "echo line-1; echo line-2; echo warning > /dev/stderr; echo line-3",
        HOUR,
    )
    .await;
    assert_eq!(end_of(&job).await, DetachedState::Exited(0));
    let all = detach().read(&job.files, 0, 1024).await.unwrap();
    assert_eq!(
        String::from_utf8(all).unwrap(),
        "line-1\nline-2\nwarning\nline-3\n"
    );
}

#[tokio::test]
async fn a_job_whose_files_are_given_relative_leaves_its_exit_code() {
    let cwd = tempfile::tempdir().unwrap();
    let rel = std::path::PathBuf::from(format!("haest-rel-{}", std::process::id()));
    let files = JobFiles::new(rel.join("job"));
    let process = detach()
        .start("echo hi; exit 3", cwd.path(), &files, HOUR)
        .await
        .unwrap();
    let job = Started {
        process,
        files,
        _dir: cwd,
    };
    let end = end_of(&job).await;
    let out = detach().read(&job.files, 0, 400).await.unwrap();
    let _ = std::fs::remove_dir_all(&rel);
    assert_eq!(
        (end, String::from_utf8_lossy(&out).as_ref()),
        (DetachedState::Exited(3), "hi\n")
    );
}

#[tokio::test]
async fn an_end_written_first_is_never_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let files = JobFiles::new(dir.path().join("job"));
    // The command writes the job's end itself, as the watchdog would at the
    // same moment, then exits with a code of its own.
    let exit = files.exit().display().to_string();
    let command = format!("printf 'expired\\n' > '{exit}'; exit 3");
    let process = detach()
        .start(&command, dir.path(), &files, HOUR)
        .await
        .unwrap();
    let job = Started {
        process,
        files,
        _dir: dir,
    };
    assert!(gone(job.process.pid as i32).await, "the job never ended");
    assert_eq!(
        detach().state(&job.process, &job.files).await,
        DetachedState::Expired,
        "the wrapper wrote its code over the end there"
    );
}

#[tokio::test]
async fn a_job_that_prints_past_the_cap_is_cut_back_and_told_so() {
    let dir = tempfile::tempdir().unwrap();
    let files = JobFiles::new(dir.path().join("job"));
    let small = RealDetach {
        cap: 100_000,
        ..detach()
    };
    // 1 MB at once; the last line once the watchdog has cut the file.
    let out = files.output().display().to_string();
    let command = format!(
        "head -c 1000000 /dev/zero | tr '\\0' x; until grep -q 'was cut' '{out}'; do sleep 0.1; done; echo last"
    );
    let process = small
        .start(&command, dir.path(), &files, HOUR)
        .await
        .unwrap();
    let job = Started {
        process,
        files,
        _dir: dir,
    };
    assert_eq!(end_of(&job).await, DetachedState::Exited(0));
    let size = small.size(&job.files).await.unwrap();
    assert!(size < 100_000, "the file was never cut back: {size} bytes");
    let all = small.read(&job.files, 0, 100_000).await.unwrap();
    let all = String::from_utf8(all).unwrap();
    assert!(all.contains("was cut"), "{all:?}");
    assert!(all.ends_with("last\n"), "{all:?}");
}

#[tokio::test]
async fn a_job_whose_path_has_no_cat_keeps_its_output() {
    let bin = tempfile::tempdir().unwrap();
    let bash = exec::which("bash", bin.path(), &env()).unwrap();
    std::os::unix::fs::symlink(&bash, bin.path().join("bash")).unwrap();
    let only_bash = ChildEnv::new([("PATH".to_string(), bin.path().display().to_string())]);
    let d = RealDetach {
        env: only_bash,
        ..detach()
    };
    let dir = tempfile::tempdir().unwrap();
    let files = JobFiles::new(dir.path().join("job"));
    let process = d
        .start("echo hi; echo there; exit 3", dir.path(), &files, HOUR)
        .await
        .unwrap();
    let job = Started {
        process,
        files,
        _dir: dir,
    };
    let end = end_of(&job).await;
    let out = d.read(&job.files, 0, 400).await.unwrap();
    assert_eq!(
        (end, String::from_utf8_lossy(&out).as_ref()),
        (DetachedState::Exited(3), "hi\nthere\n")
    );
}

/// A system whose own dirs hold no `sleep`, `mkfifo` or `cat` (NixOS,
/// Guix): the wrapper finds them on the job's PATH, so its lease still
/// holds and its output still goes through the pipe.
#[tokio::test]
async fn a_system_without_tools_in_its_own_dirs_finds_them_on_the_jobs_path() {
    let none = tempfile::tempdir().unwrap();
    let d = RealDetach {
        tool_dirs: none.path().display().to_string(),
        ..detach()
    };
    let dir = tempfile::tempdir().unwrap();
    let files = JobFiles::new(dir.path().join("job"));
    let command = "echo $$ > cmd; echo line-1; echo warning > /dev/stderr; echo line-2; sleep 30";
    let process = d
        .start(command, dir.path(), &files, Duration::from_secs(2))
        .await
        .unwrap();
    let job = Started {
        process,
        files,
        _dir: dir,
    };
    // Held until the command has run and printed: what it printed is all
    // through the pipe before its lease ends the job.
    let held = Held::of(&job);
    let cmd = pid_in(job.files.dir().parent().unwrap(), "cmd").await;
    let printed = async {
        while !d
            .read(&job.files, 0, 400)
            .await
            .unwrap()
            .ends_with(b"line-2\n")
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };
    let printed = tokio::time::timeout(LATE, printed).await.is_ok();
    drop(held);
    let state = end_of(&job).await;
    let runs_on = !gone(cmd).await;
    let out = d.read(&job.files, 0, 400).await.unwrap();
    signal_group(job.process.pid, libc::SIGKILL);
    assert_eq!(
        (
            printed,
            runs_on,
            state,
            String::from_utf8_lossy(&out).as_ref()
        ),
        (
            true,
            false,
            DetachedState::Expired,
            "line-1\nwarning\nline-2\n"
        ),
        "after its lease: (printed, the command runs on, the job stands as, its output)"
    );
}

/// Every other common signal sent to the job's group (TERM is tested
/// above; KILL and STOP no process can catch) is the command's to answer:
/// the watchdog outlives it, and still kills the job when its lease runs out.
#[tokio::test]
async fn the_other_common_signals_to_the_jobs_group_leave_its_watchdog() {
    let signals = [
        ("QUIT", libc::SIGQUIT),
        ("USR1", libc::SIGUSR1),
        ("USR2", libc::SIGUSR2),
        ("PIPE", libc::SIGPIPE),
        ("ALRM", libc::SIGALRM),
        ("HUP", libc::SIGHUP),
        ("INT", libc::SIGINT),
    ];
    let command = "trap '' QUIT USR1 USR2 PIPE ALRM HUP INT; echo $$ > cmd; sleep 30";
    // Each held from its start until its command runs and has its signal:
    // the signal reaches a job its lease has not ended yet.
    let (mut jobs, mut held) = (Vec::new(), Vec::new());
    for _ in signals {
        let job = start(command, Duration::from_secs(2)).await;
        held.push(Held::of(&job));
        jobs.push(job);
    }
    let mut cmds = Vec::new();
    for (job, (_, signal)) in jobs.iter().zip(signals) {
        cmds.push(pid_in(job.files.dir().parent().unwrap(), "cmd").await);
        signal_group(job.process.pid, signal);
    }
    drop(held);
    // With no watchdog, a command would run on to its `sleep`'s end.
    let mut ran_on = Vec::new();
    for ((job, cmd), (name, _)) in jobs.iter().zip(&cmds).zip(signals) {
        let state = end_of(job).await;
        if !gone(*cmd).await || state != DetachedState::Expired {
            ran_on.push((name, state));
        }
        signal_group(job.process.pid, libc::SIGKILL);
    }
    assert!(
        ran_on.is_empty(),
        "after their lease, these jobs' commands run on or their end is wrong: {ran_on:?}"
    );
}

#[tokio::test]
async fn a_cut_keeps_the_files_end_after_its_line() {
    let job = start("printf abcdefghij; exit 0", HOUR).await;
    assert_eq!(end_of(&job).await, DetachedState::Exited(0));
    let size = detach().cut(&job.files, 6, b"[cut]\n").await.unwrap();
    let all = detach().read(&job.files, 0, 100).await.unwrap();
    assert_eq!(
        (size, String::from_utf8_lossy(&all).as_ref()),
        (10, "[cut]\nghij")
    );
    let mode = std::fs::metadata(job.files.output()).unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o600, "the owner's alone");
    let left: Vec<_> = std::fs::read_dir(job.files.dir())
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    assert!(
        !left.iter().any(|n| n.contains("cut")),
        "a file of the cut stayed: {left:?}"
    );
}
