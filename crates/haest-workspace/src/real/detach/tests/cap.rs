//! The watchdog's cut of an output file grown past its cap.

use std::path::PathBuf;

use super::*;
use crate::real::testing::{mkfifo, release};

#[tokio::test]
async fn a_job_that_prints_past_the_cap_is_cut_back_and_told_so() {
    let dir = tempfile::tempdir().unwrap();
    let files = JobFiles::new(dir.path().join("job"));
    let small = RealDetach {
        cap: 100_000,
        ..detach()
    };
    // 1 MB at once; the last line once the watchdog has cut the file: its
    // line is in it and the file is down to the cap. The line alone is not
    // enough: it is written over the file's start before the cut, and a
    // line printed in between goes with what is cut.
    let out = files.output().display().to_string();
    let command = format!(
        "head -c 1000000 /dev/zero | tr '\\0' x; \
         until grep -q 'was cut' '{out}' && [ \"$(wc -c < '{out}')\" -le 100000 ]; do sleep 0.1; done; \
         echo last"
    );
    let process = small
        .start(&command, dir.path(), &files, HOUR)
        .await
        .unwrap();
    let job = Started::new(process, files, dir);
    assert_eq!(end_of(&job).await, DetachedState::Exited(0));
    let size = small.size(&job.files).await.unwrap();
    assert!(size < 100_000, "the file was never cut back: {size} bytes");
    let all = small.read(&job.files, 0, 100_000).await.unwrap();
    let all = String::from_utf8(all).unwrap();
    assert!(all.contains("was cut"), "{all:?}");
    assert!(all.ends_with("last\n"), "{all:?}");
}

/// The wrapper's cut-lock tries in `the_jobs_end_waits_for_its_cut_under_way`:
/// 800_000 tries at 0.05 s is about 11 hours, far past any test's wait,
/// so the wrapper there waits until the cut is let go, by event.
const HELD_LOCK_TRIES: u32 = 800_000;

/// A job of `command` with a cap of 1000 bytes, run in a dir of its own
/// beside the FIFO gates it waits at, its watchdog held part way through
/// each cut: the watchdog's `dd`, found first on its tools' PATH, is a
/// stand-in that waits at gate `dd-before` before the real one runs and at
/// `dd-after` after it. The test, not the clock, moves each cut on. Its
/// `mkdir` and `sleep` stand-ins log each call ([`log`](Self::log)).
/// `lock_tries` is the wrapper's cut-lock tries ([`LOCK_TRIES`] in prod):
/// a test that holds a cut past the wrapper's end sets enough that the
/// wait ends by event, not by clock.
struct HeldCut {
    detach: RealDetach,
    job: Started,
    gates: PathBuf,
    _tools: tempfile::TempDir,
}

/// The tool `name` in `dir`, a shell script of `body`.
fn stand_in(dir: &Path, name: &str, body: &str) {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

impl HeldCut {
    async fn start(command: &str, gates: &[&str], lock_tries: u32) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let tools = tempfile::tempdir().unwrap();
        let gate = |name: &str| dir.path().join(name);
        for name in ["dd-before", "dd-after"].iter().chain(gates) {
            mkfifo(&gate(name));
        }
        let real = |name: &str| exec::which(name, dir.path(), &env()).expect(name);
        let dd = format!(
            "read -r _ < '{}'\n'{}' \"$@\"\nread -r _ < '{}'\n",
            gate("dd-before").display(),
            real("dd").display(),
            gate("dd-after").display(),
        );
        stand_in(tools.path(), "dd", &dd);
        for name in ["mkdir", "sleep"] {
            let log = gate(&format!("{name}.log"));
            let body = format!(
                "echo \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
                log.display(),
                real(name).display()
            );
            stand_in(tools.path(), name, &body);
        }
        let detach = RealDetach {
            cap: 1000,
            tool_dirs: tools.path().display().to_string(),
            lock_tries,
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
            job: Started::new(process, files, dir),
            _tools: tools,
        }
    }

    fn gate(&self, name: &str) -> PathBuf {
        self.gates.join(name)
    }

    async fn cuts(&self) -> Cuts {
        self.detach.cuts(&self.job.files).await.unwrap()
    }

    /// Waits (up to [`LATE`]) until the count says `done` cuts are done.
    async fn settled(&self, done: u64) {
        let deadline = Instant::now() + LATE;
        while self.cuts().await != Cuts::Settled(done) {
            assert!(
                Instant::now() < deadline,
                "{done} cuts never counted done: {:?}",
                self.cuts().await
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Each call of the wrapper's stand-in tool `name` so far, a line each.
    fn log(&self, name: &str) -> String {
        std::fs::read_to_string(self.gate(&format!("{name}.log"))).unwrap_or_default()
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
    let held = HeldCut::start(command, &["go-1", "go-2", "hold"], LOCK_TRIES).await;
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
/// under way: the file's bytes are still moving.
#[tokio::test]
async fn the_watchdog_counts_each_cut_once_it_is_done() {
    let command = "read -r _ < go; head -c 2000 /dev/zero | tr '\\0' x; read -r _ < hold";
    let held = HeldCut::start(command, &["go", "hold"], LOCK_TRIES).await;
    assert_eq!(held.cuts().await, Cuts::Settled(0), "no cut yet");
    drop(waiting_at(&held.gate("go")).await);
    for at in ["dd-before", "dd-after"] {
        let gate = waiting_at(&held.gate(at)).await;
        assert_eq!(
            held.cuts().await,
            Cuts::UnderWay,
            "held at {at}, the count does not say a cut is under way"
        );
        drop(gate);
    }
    held.settled(1).await;
}

/// A cut a kill broke off never ends: once the end is written it counts as
/// not done, so no reader waits on it.
#[tokio::test]
async fn a_cut_a_kill_broke_off_counts_as_not_done() {
    let command = "head -c 2000 /dev/zero | tr '\\0' x; read -r _ < hold";
    let held = HeldCut::start(command, &["hold"], LOCK_TRIES).await;
    let _gate = waiting_at(&held.gate("dd-before")).await;
    assert_eq!(held.cuts().await, Cuts::UnderWay);
    assert!(held.detach.kill(&held.job.process, &held.job.files).await);
    assert_eq!(held.cuts().await, Cuts::Settled(0));
}

/// The job's end waits for its cut under way: once the end is written, the
/// count no longer moves, so a cut the end overtook would be counted as not
/// done though it cut the file. The wrapper's try at the cut's lock, a
/// second `mkdir` of it, says the job's command is over. The wrapper's
/// tries are the test's to set here, so under load the wait ends when
/// the cut is let go, not when its two seconds run out.
#[tokio::test]
async fn the_jobs_end_waits_for_its_cut_under_way() {
    let command = "head -c 2000 /dev/zero | tr '\\0' x; read -r _ < go || true";
    let held = HeldCut::start(command, &["go"], HELD_LOCK_TRIES).await;
    let before = waiting_at(&held.gate("dd-before")).await;
    drop(waiting_at(&held.gate("go")).await);
    let tries = |log: &str| log.lines().filter(|l| l.ends_with("cuts.lock")).count();
    until(|| held.log("mkdir"), |log| tries(log) >= 2).await;
    assert!(
        !held.job.files.exit().exists(),
        "the end was written while the cut was under way"
    );
    drop(before);
    drop(waiting_at(&held.gate("dd-after")).await);
    let end = end_of(&held.job).await;
    assert_eq!(
        (end, held.cuts().await),
        (DetachedState::Exited(0), Cuts::Settled(1))
    );
}

/// A cut holding the lock past the wrapper's tries does not hold the
/// end: after [`LOCK_TRIES`] the wrapper writes it anyway (the documented
/// exception), and `dd` may still run until the wrapper kills the group.
/// Held at `dd-before` for the whole test, so the end lands by the tries
/// running out, never by the cut finishing.
#[tokio::test]
async fn a_cut_past_the_lock_tries_does_not_hold_the_end() {
    let command = "head -c 2000 /dev/zero | tr '\\0' x; read -r _ < go || true";
    let held = HeldCut::start(command, &["go"], LOCK_TRIES).await;
    let before = waiting_at(&held.gate("dd-before")).await;
    drop(waiting_at(&held.gate("go")).await);
    let end = end_of(&held.job).await;
    assert_eq!(
        (end, held.cuts().await),
        (DetachedState::Exited(0), Cuts::Settled(0)),
        "the end was not written while the cut was still under way, \
         its count settled as not done once the end landed"
    );
    drop(before);
}

/// The cut's last count byte found no room (a full disk; here the count is
/// a link into a dir that is not there, for a moment): the watchdog adds it
/// at its next look, so the count reads under way until then, never for
/// good.
#[tokio::test]
async fn a_cut_whose_end_found_no_room_is_counted_at_the_next_look() {
    let command = "head -c 2000 /dev/zero | tr '\\0' x; read -r _ < hold";
    let held = HeldCut::start(command, &["hold"], LOCK_TRIES).await;
    drop(waiting_at(&held.gate("dd-before")).await);
    let after = waiting_at(&held.gate("dd-after")).await;
    let count = held.job.files.dir().join("cuts");
    let aside = count.with_extension("aside");
    std::fs::rename(&count, &aside).unwrap();
    // Put back by one rename over the link: a look of the watchdog between
    // two steps would find no count, make a new one and lose it to the
    // rename.
    std::os::unix::fs::symlink(held.gate("nowhere/cuts"), &count).unwrap();
    // Held in the cut, the watchdog sleeps no more till it is over.
    let sleeps = held.log("sleep").lines().count();
    drop(after);
    until(|| held.log("sleep"), |log| log.lines().count() > sleeps).await;
    std::fs::rename(&aside, &count).unwrap();
    held.settled(1).await;
}

/// Once a reader waits at the FIFO `path` (`read -r _ < path`), its write
/// end: the reader goes on once that is dropped. The open blocks until the
/// reader comes, so the wait ends at that event however late a loaded
/// machine makes it. A reader not there within [`LATE`] fails the test,
/// the open let go ([`release`]) so the test ends instead of hanging.
async fn waiting_at(path: &Path) -> std::fs::File {
    let opening = tokio::task::spawn_blocking({
        let path = path.to_path_buf();
        move || std::fs::OpenOptions::new().write(true).open(path)
    });
    let Ok(opened) = tokio::time::timeout(LATE, opening).await else {
        release(path);
        panic!("nothing ever waited at {} in {LATE:?}", path.display());
    };
    let opened = opened.expect("the open's thread panicked");
    opened.unwrap_or_else(|e| panic!("cannot open {}: {e}", path.display()))
}

/// Waits (up to [`LATE`]) until what `read` gives holds `done`.
async fn until(read: impl Fn() -> String, done: impl Fn(&str) -> bool) {
    let deadline = Instant::now() + LATE;
    while !done(&read()) {
        assert!(Instant::now() < deadline, "never came: {:?}", read());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
