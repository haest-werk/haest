use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use super::{LeftRunning, RunFailure, run};
use crate::{key_failure::KeyFailure, scratch::Scratch};

/// The process's PATH, so a command finds `sleep`, `seq` and `cat`.
fn env() -> BTreeMap<String, String> {
    let path = std::env::var("PATH").unwrap_or_default();
    BTreeMap::from([("PATH".to_string(), path)])
}

/// A command that holds its output open from a pipeline stage `sh` does not
/// wait out, until `release` exists in `dir` (or 20 seconds have passed, so
/// a test that fails first leaves nothing running for long).
fn held_until_released(dir: &Scratch) -> String {
    format!(
        "for i in $(seq 400); do [ -e '{}' ] && break; sleep 0.05; done | cat",
        dir.path("release").display()
    )
}

/// What a run left running, once the test makes `release`: it reads as
/// [`ended`](LeftRunning::ended) within the 20 seconds the command gives
/// itself. Asked through `ended` alone, as `key_command` asks: taking the
/// output off the channel first leaves `ended` nothing to see until the
/// reader thread drops its end.
fn ends_once_released(dir: &Scratch, left: &LeftRunning) {
    std::fs::write(dir.path("release"), "").unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !left.ended() {
        assert!(
            Instant::now() < deadline,
            "released, but the output stayed open"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A run past its timeout stops `sh`, not the rest of the pipeline: what
/// still runs holds the output, and the failure carries it until it ends.
#[test]
fn a_run_stopped_at_its_timeout_hands_over_what_still_runs() {
    let dir = Scratch::new("keyproc-timeout");
    let failed = run(
        &held_until_released(&dir),
        &env(),
        Duration::from_millis(300),
    );
    let Err(RunFailure {
        why: KeyFailure::Timeout(_),
        left_running: Some(left),
    }) = &failed
    else {
        panic!("{:?}", failed.err().map(|f| f.why));
    };
    assert!(!left.ended(), "the leftovers ended with `sh`");
    ends_once_released(&dir, left);
}

/// A command whose `sh` ended but left something holding its output (a
/// helper started in the background) gives no key once the timeout is
/// over, and hands over what holds the output.
#[test]
fn output_held_past_the_timeout_gives_no_key() {
    let dir = Scratch::new("keyproc-held");
    let cmd = format!("{{ {}; }} & echo k", held_until_released(&dir));
    let failed = run(&cmd, &env(), Duration::from_millis(300));
    let Err(RunFailure {
        why: KeyFailure::OutputHeld(_),
        left_running: Some(left),
    }) = &failed
    else {
        panic!("{:?}", failed.err().map(|f| f.why));
    };
    ends_once_released(&dir, left);
}

/// A run that ends with its output closed leaves nothing running.
#[test]
fn a_run_that_ends_leaves_nothing_running() {
    let failed = run(
        "echo vault sealed >&2; exit 3",
        &env(),
        Duration::from_secs(10),
    );
    let Err(RunFailure {
        why: KeyFailure::Exit { said, .. },
        left_running: None,
    }) = &failed
    else {
        panic!("{:?}", failed.err().map(|f| f.why));
    };
    assert_eq!(said.as_deref(), Some("vault sealed"));
}
