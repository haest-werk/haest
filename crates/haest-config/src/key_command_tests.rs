//! [`Held`] driven with explicit moments and run results: no clock is read
//! and nothing runs, but in the last test, which checks the clocks
//! [`KeyCommand`] reads. Running a command is key_process_tests.rs.

use std::{
    collections::BTreeMap,
    sync::mpsc,
    time::{Duration, Instant},
};

use super::{Held, KeyCommand, LEFTOVERS_HOLD, Next, When};
use crate::{
    key_failure::KeyFailure,
    key_process::{DEFAULT_TIMEOUT, RunFailure},
};

/// The command in the variable.
const CMD: &str = "vault read anthropic";

/// When a test starts, on both clocks.
#[derive(Clone, Copy)]
struct Start(When);

impl Start {
    fn now() -> Self {
        Self(When::now())
    }

    /// `secs` seconds later, on both clocks.
    fn after(self, secs: u64) -> When {
        self.at(secs, secs)
    }

    /// `wall` seconds later on the wall clock and `mono` on the monotonic
    /// one.
    fn at(self, wall: u64, mono: u64) -> When {
        When {
            wall: self.0.wall + Duration::from_secs(wall),
            mono: self.0.mono + Duration::from_secs(mono),
        }
    }
}

/// The command `held` runs for an ask at `at`; panics when it answers.
fn runs(held: &Held, at: When) -> String {
    match held.next(at, CMD) {
        Next::Run(command) => command.to_string(),
        Next::Answer(answer) => panic!("answered {answer:?} with no run"),
    }
}

/// What `held` answers an ask at `at` with; panics when it runs something.
fn answers(held: &Held, at: When) -> Result<String, KeyFailure> {
    match held.next(at, CMD) {
        Next::Answer(answer) => answer,
        Next::Run(command) => panic!("ran {command}"),
    }
}

/// A run that printed `out`.
fn printed(out: &str) -> Result<String, RunFailure> {
    Ok(out.to_string())
}

/// A run that failed, saying `why`.
fn failed(why: &str) -> Result<String, RunFailure> {
    Err(KeyFailure::Spawn(why.to_string()).into())
}

/// A run stopped at its timeout with something still holding its output,
/// until the sender is dropped.
fn stopped() -> (Result<String, RunFailure>, mpsc::Sender<String>) {
    let (tx, rx) = mpsc::channel();
    let why = KeyFailure::Timeout(Duration::from_secs(30));
    (Err(RunFailure::stopped(why, rx)), tx)
}

fn spawn_failed(got: &Result<String, KeyFailure>, said: &str) -> bool {
    matches!(got, Err(KeyFailure::Spawn(s)) if s == said)
}

/// With no renew_command, renewing is running the same command again
/// (AWS's credential_process, kubectl's exec plugins): a minute before the
/// key expires, the next ask gets a fresh one.
#[test]
fn a_key_about_to_expire_is_renewed_by_running_its_command_again() {
    let (start, mut held) = (Start::now(), Held::Never);
    let t0 = start.after(0);
    assert_eq!(runs(&held, t0), CMD);
    let first = held.record(t0, t0, printed(r#"{"key": "k1", "expires_in": 120}"#));
    assert_eq!(first.as_deref(), Ok("k1"));
    assert_eq!(answers(&held, start.after(30)).as_deref(), Ok("k1"));
    let t61 = start.after(61);
    assert_eq!(runs(&held, t61), CMD);
    assert_eq!(held.record(t61, t61, printed("k2")).as_deref(), Ok("k2"));
}

/// A renew_command the answer names runs in place of the first command.
#[test]
fn an_answers_renew_command_renews_it() {
    let (start, mut held) = (Start::now(), Held::Never);
    let t0 = start.after(0);
    let answer = r#"{"key": "first", "expires_in": 120, "renew_command": "vault renew"}"#;
    let _ = held.record(t0, t0, printed(answer));
    assert_eq!(runs(&held, start.after(61)), "vault renew");
}

/// A command that failed (a vault still locked when the conversation
/// started) is tried again once a while has passed, not at every ask and
/// not never.
#[test]
fn a_failed_first_run_is_tried_again_after_a_while() {
    let (start, mut held) = (Start::now(), Held::Never);
    let t0 = start.after(0);
    assert!(spawn_failed(
        &held.record(t0, t0, failed("locked")),
        "locked"
    ));
    assert!(spawn_failed(&answers(&held, start.after(5)), "locked"));
    let t11 = start.after(11);
    assert_eq!(runs(&held, t11), CMD);
    assert_eq!(held.record(t11, t11, printed("k")).as_deref(), Ok("k"));
}

/// A failure's wait counts from when its run ended: a command that hangs
/// until the timeout is not run again at the next ask.
#[test]
fn a_failure_waits_from_when_its_run_ended() {
    let (start, mut held) = (Start::now(), Held::Never);
    let _ = held.record(start.after(0), start.after(30), failed("hung"));
    assert!(spawn_failed(&answers(&held, start.after(35)), "hung"));
    assert_eq!(runs(&held, start.after(40)), CMD);
}

/// A run stopped at its timeout may leave what it started running with the
/// output open (a vault that hangs). No new run starts beside it, however
/// long ago the last one ended: a hung command never piles up copies of
/// itself. Once the last of it ends, the next ask runs.
#[test]
fn no_run_starts_while_a_stopped_runs_leftovers_hold_its_output() {
    let (start, mut held) = (Start::now(), Held::Never);
    let (run, leftovers) = stopped();
    let _ = held.record(start.after(0), start.after(0), run);
    let later = answers(&held, start.after(60));
    assert!(matches!(later, Err(KeyFailure::Timeout(_))), "{later:?}");
    drop(leftovers);
    assert_eq!(runs(&held, start.after(60)), CMD);
}

/// Leftovers that never close the output (a helper started in the
/// background that inherited it) hold the next run back for
/// [`LEFTOVERS_HOLD`] at most, not until a restart: then one more run
/// starts, which may find the helper already up.
#[test]
fn leftovers_that_never_end_hold_the_next_run_back_only_so_long() {
    let (start, mut held) = (Start::now(), Held::Never);
    let (run, _leftovers) = stopped();
    let _ = held.record(start.after(0), start.after(0), run);
    let hold = LEFTOVERS_HOLD.as_secs();
    let held_back = answers(&held, start.after(hold - 1));
    assert!(
        matches!(held_back, Err(KeyFailure::Timeout(_))),
        "{held_back:?}"
    );
    assert_eq!(runs(&held, start.after(hold)), CMD);
}

/// A key is checked against the time its run ENDED: a command slow enough
/// that the key it prints expired while it ran is refused.
#[test]
fn a_key_that_expired_while_its_command_ran_is_refused() {
    let (start, mut held) = (Start::now(), Held::Never);
    let answer = printed(r#"{"key": "k", "expires_in": 1}"#);
    let got = held.record(start.after(0), start.after(2), answer);
    assert!(matches!(got, Err(KeyFailure::ExpiredAlready(_))), "{got:?}");
}

/// A renewal that hangs past the key's expiry does not hand the old key
/// out: it expired while the renewal ran.
#[test]
fn a_renewal_that_outlasts_the_key_answers_why_not_the_old_key() {
    let (start, mut held) = (Start::now(), Held::Never);
    let t0 = start.after(0);
    let answer = r#"{"key": "first", "expires_in": 120, "renew_command": "vault renew"}"#;
    let _ = held.record(t0, t0, printed(answer));
    let t119 = start.after(119);
    assert_eq!(runs(&held, t119), "vault renew");
    let renewed = held.record(t119, start.after(121), failed("hung"));
    assert!(
        matches!(renewed, Err(KeyFailure::Expired(_))),
        "{renewed:?}"
    );
}

/// A failure waits on the monotonic clock: the wall clock set back an hour
/// (a correction, a machine waking) does not hold the next run back.
#[test]
fn a_wall_clock_set_back_does_not_stretch_a_failures_wait() {
    let (start, mut held) = (Start::now(), Held::Never);
    let t = start.at(3_600, 0);
    let _ = held.record(t, t, failed("locked"));
    assert_eq!(runs(&held, start.at(0, 11)), CMD);
}

/// Asking why there is no key is what the last run left, even once that
/// run's wait is over.
#[test]
fn why_none_reports_the_last_run() {
    let (start, mut held) = (Start::now(), Held::Never);
    assert!(held.why_none(start.after(0).wall).is_none());
    let t0 = start.after(0);
    let first = held.record(t0, t0, failed("locked"));
    assert_eq!(held.why_none(start.after(60).wall), first.err());
}

/// A renewal that fails while the key still works keeps the key, and is not
/// tried again at every ask. Once the key has expired, the command that
/// first printed it runs in the renewal's place; when that fails too, the
/// ask says why there is none: that command's own failure.
#[test]
fn a_failed_renewal_keeps_the_key_until_it_expires_then_says_why() {
    let (start, mut held) = (Start::now(), Held::Never);
    let t0 = start.after(0);
    let answer = r#"{"key": "first", "expires_in": 120, "renew_command": "vault renew"}"#;
    let _ = held.record(t0, t0, printed(answer));
    let t61 = start.after(61);
    assert_eq!(runs(&held, t61), "vault renew");
    let kept = held.record(t61, t61, failed("vault sealed"));
    assert_eq!(kept.as_deref(), Ok("first"));
    assert_eq!(answers(&held, start.after(65)).as_deref(), Ok("first"));
    assert!(held.why_none(start.after(65).wall).is_none());
    let t125 = start.after(125);
    assert_eq!(runs(&held, t125), CMD);
    let why = held.record(t125, t125, failed("login needed"));
    let Err(KeyFailure::Expired(last)) = &why else {
        panic!("{why:?}");
    };
    assert!(
        matches!(&**last, KeyFailure::Spawn(s) if s == "login needed"),
        "{last:?}"
    );
}

/// A renew_command that fails for good (a refresh token revoked) does not
/// leave the key dead until a restart: once the key has expired, the
/// command that first printed it fetches a new one. Before it expires the
/// renewal is still asked, as a refresh is quieter than a login.
#[test]
fn an_expired_key_whose_renewal_failed_is_fetched_by_its_first_command() {
    let (start, mut held) = (Start::now(), Held::Never);
    let t0 = start.after(0);
    let answer = r#"{"key": "k1", "expires_in": 120, "renew_command": "vault renew"}"#;
    let _ = held.record(t0, t0, printed(answer));
    let t61 = start.after(61);
    assert_eq!(runs(&held, t61), "vault renew");
    let _ = held.record(t61, t61, failed("token revoked"));
    assert_eq!(runs(&held, start.after(75)), "vault renew");
    let t125 = start.after(125);
    assert_eq!(runs(&held, t125), CMD);
    assert_eq!(held.record(t125, t125, printed("k2")).as_deref(), Ok("k2"));
}

/// [`KeyCommand`] reads the end of a run once it is over: a failure of a run
/// that took 300 ms is dated no sooner, so its wait counts from there.
#[test]
fn a_failure_is_dated_when_its_run_ended() {
    let path = std::env::var("PATH").unwrap_or_default();
    let env = BTreeMap::from([("PATH".to_string(), path)]);
    let command = KeyCommand::new("sleep 0.3; exit 3".into());
    let before = Instant::now();
    assert!(command.key(&env, DEFAULT_TIMEOUT).is_err());
    let Held::Failed(failed) = &*command.lock() else {
        panic!("no failure held");
    };
    assert!(failed.ended >= before + Duration::from_millis(300));
}
