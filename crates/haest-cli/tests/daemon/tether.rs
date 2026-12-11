//! A test process that ends before its drops run (SIGKILL, a runner's
//! timeout) leaves no background session running: its control dirs'
//! tether ends them.

use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use crate::support::{
    ControlDir, FakeModel, Home, Reply,
    background::Background,
    reaped::{Found, Reaped, Watched},
};

/// Set in the copy of this test binary that
/// `a_background_session_ends_with_its_test_process_killed` starts.
const COPY: &str = "HAEST_TEST_TETHER_COPY";

/// In the copy (unset: it does nothing): a background session started, its
/// pid and dirs printed, then a wait to be killed.
#[test]
fn in_a_copy_a_background_session_starts_and_its_test_waits_to_be_killed() {
    if std::env::var_os(COPY).is_none() {
        return;
    }
    let home = Home::new("tether");
    let dir = ControlDir::new("tether");
    let model = FakeModel::new([Reply::Text("hi".into())]);
    home.serve(&model);
    let (bg, _) = Background::start(&home, &dir, &[]);
    let pid = bg.pid().expect("the session runs");
    println!("SESSION {pid} {} {}", home.0.display(), dir.0.display());
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn a_background_session_ends_with_its_test_process_killed() {
    let exe = std::env::current_exe().unwrap();
    let mut copy = Reaped(
        Command::new(exe)
            .args([
                "--exact",
                "tether::in_a_copy_a_background_session_starts_and_its_test_waits_to_be_killed",
                "--nocapture",
            ])
            .env(COPY, "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let said = BufReader::new(copy.stdout.take().unwrap())
        .lines()
        .map_while(Result::ok)
        .find_map(|l| l.strip_prefix("SESSION ").map(str::to_string))
        .expect("the copy never said which session it started");
    let mut said = said.split(' ');
    let (pid, home, dir) = (said.next(), said.next(), said.next());
    let session = Found::read(pid.unwrap().parse().unwrap()).expect("the session runs");
    // Killed when this test ends if the tether did not end it.
    let left = Watched(session.clone());

    assert!(copy.signal(libc::SIGKILL), "the copy ended first");
    copy.wait().unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while session.now().is_some() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let ended = session.now().is_none();
    drop(left);
    // The tether's last step: the run's control dirs go. Not the copy's
    // home, which is the test's own.
    let dir = std::path::Path::new(dir.expect("the copy said its control dir"));
    while dir.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let dir_left = dir.exists();
    let _ = std::fs::remove_dir_all(home.expect("the copy said its home"));
    if dir_left {
        let _ = std::fs::remove_dir_all(dir);
    }
    assert!(ended, "the session runs on after its test process");
    assert!(!dir_left, "the control dir outlives its test process");
}
