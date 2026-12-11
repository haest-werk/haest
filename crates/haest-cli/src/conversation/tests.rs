//! How the conversation is served, as the build is told it.

use super::*;

/// A conversation served as `input`, `stdio` and `daemon` say.
fn how(input: Option<&str>, stdio: bool, daemon: Option<&str>) -> How {
    How {
        stdio,
        daemon: daemon.map(String::from),
        input: input.map(String::from),
        pane: false,
        wake_on_arrival: true,
    }
}

/// Print mode ends the conversation once nothing is due, so the build is
/// told a job's end wakes nothing; the REPL, stdio and the background
/// serve it on. What the flags asked rides along.
#[test]
fn only_print_mode_settles_when_idle() {
    let base = BuildOptions {
        resume: haest::runtime::Resume::Latest,
        ..BuildOptions::default()
    };
    let settles = |how: How| how.build_options(base.clone()).settles_when_idle;
    assert!(settles(how(Some("fix it"), false, None)), "print mode");
    assert!(!settles(how(None, false, None)), "the REPL");
    assert!(!settles(how(None, true, None)), "stdio");
    assert!(!settles(how(None, false, Some("s1"))), "the background");
    let opts = how(Some("fix it"), false, None).build_options(base.clone());
    assert_eq!(opts.resume, base.resume);
}
