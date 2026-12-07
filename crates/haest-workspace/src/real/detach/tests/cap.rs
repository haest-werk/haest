//! The watchdog's cut of an output file grown past its cap.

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

/// What a job prints while the watchdog cuts its file never lands before
/// the line that says what went: the model would read it as printed after
/// that cut. The watchdog's `dd`, found first on its tools' PATH, is a
/// stand-in that waits at a gate before the real one runs and at another
/// after it, and the job prints a line at each (`go-1`, `go-2`): the test,
/// not the clock, puts each line inside the cut.
#[tokio::test]
async fn what_a_job_prints_during_its_cut_never_lands_before_the_line() {
    let dir = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let gates = dir.path().to_path_buf();
    let gate = |name: &str| gates.join(name);
    for name in ["dd-before", "dd-after", "go-1", "go-2", "hold"] {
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
    let small = RealDetach {
        cap: 1000,
        tool_dirs: tools.path().display().to_string(),
        ..detach()
    };
    let files = JobFiles::new(dir.path().join("job"));
    let command = "head -c 2000 /dev/zero | tr '\\0' x; echo; \
                   read -r _ < go-1; echo during-1; \
                   read -r _ < go-2; echo during-2; read -r _ < hold";
    let process = small
        .start(command, dir.path(), &files, HOUR)
        .await
        .unwrap();
    let job = Started {
        process,
        files,
        _dir: dir,
    };
    let text = || std::fs::read_to_string(job.files.output()).unwrap_or_default();

    let steps = [
        ("dd-before", "go-1", "during-1\n"),
        ("dd-after", "go-2", "during-2\n"),
    ];
    for (at, go, line) in steps {
        let held = waiting_at(&gate(at)).await;
        // The line is written before the file is cut back: a reader that
        // sees the file shrink and starts over never reads old output first.
        assert!(
            text().starts_with("[haest:"),
            "held at {at}, the file does not start with the cut's line: {:?}",
            text()
        );
        drop(waiting_at(&gate(go)).await);
        until(&text, |t| t.ends_with(line)).await;
        drop(held);
    }

    let all = small.read(&job.files, 0, 10_000).await.unwrap();
    let all = String::from_utf8(all).unwrap();
    let lines: Vec<&str> = all.lines().collect();
    assert!(
        lines.first().is_some_and(|l| l.starts_with("[haest:"))
            && lines.last() == Some(&"during-2"),
        "the cut file does not start with its line, then what the job printed last: {all:?}"
    );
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
