//! The list for real, with `sh` children. A test that ends the children
//! runs in a copy of this test binary of its own: the call marks the whole
//! process ending for good.

use std::{
    os::unix::process::{CommandExt, ExitStatusExt},
    path::Path,
    process::{Command, ExitStatus, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use super::{
    end_children,
    kill::{group_of, signal_group},
    list::Group,
};
use crate::testing::{GroupGuard, in_a_copy};

#[test]
fn no_group_is_the_callers_own_or_every_process() {
    // Never signalled for real: kill(-1) reaches everything the user owns.
    assert_eq!(group_of(0), None);
    assert_eq!(group_of(1), None);
    assert_eq!(group_of(u32::MAX), None);
    assert_eq!(group_of(4242), Some(4242));
}

/// signal_group(0) would be kill(0): SIGKILL to the caller's own process
/// group, which the copy leads. (1, kill(-1), is never tried: it would
/// reach every process the user owns; the test above checks the refusal
/// without a signal.)
#[test]
fn signal_group_never_signals_the_callers_own_group() {
    if in_a_copy("children::tests::signal_group_never_signals_the_callers_own_group") {
        signal_group(0, libc::SIGKILL);
    }
}

/// A group whose shell forks without pause: on macOS a group kill misses a
/// child forked at that moment, and SIGKILL through `signal_group` still
/// leaves none. A try where the kill lands between forks proves nothing,
/// so it runs many.
///
/// It bites only on macOS (and other systems with that race). On Linux,
/// whose fork shuts the race, it passes with or without the rounds: a
/// green Linux run is no coverage of them. In a Linux container whose PID
/// 1 reaps nothing (Docker without `--init`), it fails for no bug: a killed
/// `sleep` orphaned there stays a zombie, which Linux counts as one of the
/// group.
#[test]
fn a_sigkill_to_a_group_that_forks_leaves_none_of_it() {
    let tmp = tempdir();
    for n in 0..30 {
        let ready = format!("forking-{n}");
        let script = format!(": > {ready}; while :; do sleep 600 & done");
        let mut child = Command::new("/bin/sh")
            .args(["-c", &script])
            .current_dir(&tmp.0)
            .env("PATH", "/usr/bin:/bin")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        let group = GroupGuard::new(child.id());
        written(&tmp.0, &[&ready]);
        signal_group(child.id(), libc::SIGKILL);
        child.wait().unwrap();
        // A member killed is gone in a moment; one the kill missed runs on.
        let deadline = Instant::now() + Duration::from_secs(2);
        while group.runs() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!group.runs(), "try {n}: a child of the group runs on");
    }
}

/// How a child ended, and when.
struct Ended {
    status: ExitStatus,
    at: Instant,
}

/// `script` under `sh` in a process group of its own, listed: a server
/// (its stdin a pipe the list closes) or, with `server` false, a command.
/// Once it has set its traps it writes `ready` in `dir`. A thread reaps
/// it, then takes it off the list, and says how it ended.
fn start(dir: &Path, script: &str, server: bool) -> mpsc::Receiver<Ended> {
    let script = format!("{script}\n");
    let mut child = Command::new("/bin/sh")
        .args(["-c", &script])
        .current_dir(dir)
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .process_group(0)
        .spawn()
        .unwrap();
    let stdin = Arc::new(Mutex::new(child.stdin.take()));
    let mut group = if server {
        Group::enter_server(child.id(), move || drop(stdin.lock().unwrap().take()))
    } else {
        Group::enter(child.id())
    };
    let (said, ended) = mpsc::channel();
    std::thread::spawn(move || {
        let status = child.wait().unwrap();
        group.done();
        let _ = said.send(Ended {
            status,
            at: Instant::now(),
        });
    });
    ended
}

/// Waits (10 s at most) until each of `files` is in `dir`.
fn written(dir: &Path, files: &[&str]) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !files.iter().all(|f| dir.join(f).exists()) {
        assert!(Instant::now() < deadline, "never written: {files:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A command gets SIGTERM at once. A server is asked by its stdin's close
/// first, as MCP's stdio shutdown asks: one that ends then gets no signal,
/// one that runs on gets SIGTERM at half the grace, one that ignores that
/// too SIGKILL once the grace is over. From then on a new child is killed
/// as it is listed.
#[test]
fn a_server_is_asked_by_its_stdin_then_sigterm_then_sigkill() {
    if !in_a_copy("children::tests::a_server_is_asked_by_its_stdin_then_sigterm_then_sigkill") {
        return;
    }
    let tmp = tempdir();
    let dir = tmp.0.as_path();
    let run_on = "while :; do sleep 0.1; done";
    let command = start(
        dir,
        &format!("trap 'exit 4' TERM; echo > command; {run_on}"),
        false,
    );
    let at_eof = start(
        dir,
        "trap 'echo > eof-termed; exit 5' TERM; echo > eof; cat > /dev/null",
        true,
    );
    let at_term = start(
        dir,
        &format!("trap 'exit 3' TERM; echo > term; cat > /dev/null; {run_on}"),
        true,
    );
    let at_kill = start(
        dir,
        &format!("trap '' TERM; echo > kill; cat > /dev/null; {run_on}"),
        true,
    );
    written(dir, &["command", "eof", "term", "kill"]);

    let grace = Duration::from_secs(2);
    let started = Instant::now();
    end_children(grace);
    let took = started.elapsed();
    let half = started + grace / 2;
    let wait = |ended: mpsc::Receiver<Ended>| ended.recv_timeout(Duration::from_secs(10)).unwrap();

    let command = wait(command);
    assert_eq!(command.status.code(), Some(4));
    assert!(command.at < half, "the command's SIGTERM waited");
    let at_eof = wait(at_eof);
    assert_eq!(at_eof.status.code(), Some(0), "a signal ended it");
    assert!(!dir.join("eof-termed").exists(), "it got SIGTERM");
    let at_term = wait(at_term);
    assert_eq!(at_term.status.code(), Some(3));
    assert!(at_term.at >= half, "SIGTERM before half the grace");
    let at_kill = wait(at_kill);
    assert_eq!(at_kill.status.signal(), Some(libc::SIGKILL));
    assert!(took >= grace, "killed before the grace was over: {took:?}");
    assert!(took < grace + Duration::from_secs(2), "took {took:?}");

    let late = wait(start(dir, run_on, true));
    assert_eq!(late.status.signal(), Some(libc::SIGKILL));
}

/// A fresh directory under the system temp dir, removed on drop.
struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tempdir() -> TempDir {
    let dir = std::env::temp_dir().join(format!("haest-core-children-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
}
