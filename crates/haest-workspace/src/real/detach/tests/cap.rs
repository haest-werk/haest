//! The watchdog's cut of an output file grown past its cap.

use std::path::PathBuf;

use super::*;
use crate::real::testing::mkfifo;

#[tokio::test]
async fn a_job_that_prints_past_the_cap_is_cut_back_and_told_so() {
    let dir = tempfile::tempdir().unwrap();
    let files = JobFiles::new(dir.path().join("job"));
    let small = RealDetach {
        cap: 100_000,
        ..detach()
    };
    // 1 MB at once, then a second for the watchdog to look.
    let command = "head -c 1000000 /dev/zero | tr '\\0' x; sleep 3; echo last";
    let process = small
        .start(command, dir.path(), &files, HOUR)
        .await
        .unwrap();
    let job = Started {
        process,
        files,
        _dir: dir,
    };
    assert_eq!(
        end_of(&job, Duration::from_secs(10)).await,
        DetachedState::Exited(0)
    );
    let size = small.size(&job.files).await.unwrap();
    assert!(size < 100_000, "the file was never cut back: {size} bytes");
    let all = small.read(&job.files, 0, 100_000).await.unwrap();
    let all = String::from_utf8(all).unwrap();
    assert!(all.contains("was cut"), "{all:?}");
    assert!(all.ends_with("last\n"), "{all:?}");
}

/// A job of `command` with a cap of 1000 bytes, run in a dir of its own
/// beside the FIFO gates it waits at, its watchdog held part way through
/// each cut: the watchdog's `dd`, found first on its tools' PATH, is a
/// stand-in that waits at gate `dd-before` before the real one runs and at
/// `dd-after` after it. The test, not the clock, moves each cut on.
struct HeldCut {
    detach: RealDetach,
    job: Started,
    gates: PathBuf,
    _tools: tempfile::TempDir,
}

impl HeldCut {
    async fn start(command: &str, gates: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let tools = tempfile::tempdir().unwrap();
        let gate = |name: &str| dir.path().join(name);
        for name in ["dd-before", "dd-after"].iter().chain(gates) {
            mkfifo(&gate(name));
        }
        let dd = exec::which("dd", dir.path(), &env()).expect("dd");
        let stand_in = tools.path().join("dd");
        std::fs::write(
            &stand_in,
            format!(
                "#!/bin/sh\nread -r _ < '{}'\n'{}' \"$@\"\nread -r _ < '{}'\n",
                gate("dd-before").display(),
                dd.display(),
                gate("dd-after").display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
        let detach = RealDetach {
            cap: 1000,
            tool_dirs: tools.path().display().to_string(),
            ..detach()
        };
        let files = JobFiles::new(dir.path().join("job"));
        let process = detach
            .start(command, dir.path(), &files, HOUR)
            .await
            .unwrap();
        Self {
            detach,
            gates: dir.path().to_path_buf(),
            job: Started {
                process,
                files,
                _dir: dir,
            },
            _tools: tools,
        }
    }

    fn gate(&self, name: &str) -> PathBuf {
        self.gates.join(name)
    }

    async fn cuts(&self) -> Option<u64> {
        self.detach.cuts(&self.job.files).await.unwrap()
    }
}

/// What a job prints while the watchdog cuts its file never lands before
/// the line that says what went: the model would read it as printed after
/// that cut. The job prints a line at each of the watchdog's held steps
/// (`go-1`, `go-2`): the test, not the clock, puts each line inside the cut.
#[tokio::test]
async fn what_a_job_prints_during_its_cut_never_lands_before_the_line() {
    let command = "head -c 2000 /dev/zero | tr '\\0' x; echo; \
                   read -r _ < go-1; echo during-1; \
                   read -r _ < go-2; echo during-2; read -r _ < hold";
    let held = HeldCut::start(command, &["go-1", "go-2", "hold"]).await;
    let text = || std::fs::read_to_string(held.job.files.output()).unwrap_or_default();

    let steps = [
        ("dd-before", "go-1", "during-1\n"),
        ("dd-after", "go-2", "during-2\n"),
    ];
    for (at, go, line) in steps {
        let gate = waiting_at(&held.gate(at)).await;
        // The line is written before the file is cut back: a reader that
        // sees the file shrink and starts over never reads old output first.
        assert!(
            text().starts_with("[haest:"),
            "held at {at}, the file does not start with the cut's line: {:?}",
            text()
        );
        drop(waiting_at(&held.gate(go)).await);
        until(&text, |t| t.ends_with(line)).await;
        drop(gate);
    }

    let all = held.detach.read(&held.job.files, 0, 10_000).await.unwrap();
    let all = String::from_utf8(all).unwrap();
    let lines: Vec<&str> = all.lines().collect();
    assert!(
        lines.first().is_some_and(|l| l.starts_with("[haest:"))
            && lines.last() == Some(&"during-2"),
        "the cut file does not start with its line, then what the job printed last: {all:?}"
    );
}

/// The watchdog counts each cut once it is done, so a reader that sees the
/// count move knows its offset points into another file, however far that
/// file has grown since. Held before the real `dd` and after it, the cut is
/// under way (None): the file's bytes are still moving.
#[tokio::test]
async fn the_watchdog_counts_each_cut_once_it_is_done() {
    let command = "read -r _ < go; head -c 2000 /dev/zero | tr '\\0' x; read -r _ < hold";
    let held = HeldCut::start(command, &["go", "hold"]).await;
    assert_eq!(held.cuts().await, Some(0), "no cut yet");
    drop(waiting_at(&held.gate("go")).await);
    for at in ["dd-before", "dd-after"] {
        let gate = waiting_at(&held.gate(at)).await;
        assert_eq!(
            held.cuts().await,
            None,
            "held at {at}, the count does not say a cut is under way"
        );
        drop(gate);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while held.cuts().await != Some(1) {
        assert!(
            Instant::now() < deadline,
            "the cut was never counted done: {:?}",
            held.cuts().await
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A cut the job's end broke off never ends: once the end is written it
/// counts as not done, so no reader waits on it.
#[tokio::test]
async fn a_cut_the_jobs_end_broke_off_counts_as_not_done() {
    let command = "head -c 2000 /dev/zero | tr '\\0' x; read -r _ < hold";
    let held = HeldCut::start(command, &["hold"]).await;
    let _gate = waiting_at(&held.gate("dd-before")).await;
    assert_eq!(held.cuts().await, None, "the cut is under way");
    assert!(held.detach.kill(&held.job.process, &held.job.files).await);
    assert_eq!(held.cuts().await, Some(0));
}

/// Once a reader waits at the FIFO `path` (`read -r _ < path`), its write
/// end: the reader goes on once that is dropped. Opened without blocking (no
/// reader yet: ENXIO, tried again), so a reader that never comes fails the
/// test instead of hanging it.
async fn waiting_at(path: &Path) -> std::fs::File {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let opened = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path);
        match opened {
            Ok(fifo) => return fifo,
            Err(e) if e.raw_os_error() == Some(libc::ENXIO) && Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(e) => panic!("nothing ever waited at {}: {e}", path.display()),
        }
    }
}

/// Waits (10 s at most) until what `read` gives holds `done`.
async fn until(read: impl Fn() -> String, done: impl Fn(&str) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(&read()) {
        assert!(Instant::now() < deadline, "never came: {:?}", read());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
