use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use super::{Held, Runner, When};
use crate::{key_failure::KeyFailure, key_process::DEFAULT_TIMEOUT, scratch::Scratch};

/// The environment a command runs in: the process's PATH, so it finds
/// `printf`, `wc` and `tr` the way it would at a real prompt.
fn env() -> BTreeMap<String, String> {
    let path = std::env::var("PATH").unwrap_or_default();
    BTreeMap::from([("PATH".to_string(), path)])
}

/// When a test starts, on both clocks a run reads.
#[derive(Clone, Copy)]
struct Start(When);

impl Start {
    fn now() -> Self {
        Self(When::now())
    }

    /// An ask `secs` seconds later, on both clocks.
    fn after(self, env: &BTreeMap<String, String>, secs: u64) -> Runner<'_> {
        self.at(env, secs, secs)
    }

    /// An ask `wall` seconds later on the wall clock and `mono` on the
    /// monotonic one.
    fn at(self, env: &BTreeMap<String, String>, wall: u64, mono: u64) -> Runner<'_> {
        let When { wall: w, mono: m } = self.0;
        Runner {
            env,
            timeout: DEFAULT_TIMEOUT,
            at: When {
                wall: w + Duration::from_secs(wall),
                mono: m + Duration::from_secs(mono),
            },
        }
    }
}

/// With no renew_command, renewing is running the same command again
/// (AWS's credential_process, kubectl's exec plugins): a minute before the
/// key expires, the next ask gets a fresh one.
#[test]
fn a_key_about_to_expire_is_renewed_by_running_its_command_again() {
    let dir = Scratch::new("keyrenew-same");
    let cmd = format!(
        "{}; printf '{{\"key\": \"k%s\", \"expires_in\": 120}}' $(wc -l < '{}' | tr -d ' ')",
        dir.mark("runs"),
        dir.path("runs").display()
    );
    let (env, start, mut held) = (env(), Start::now(), Held::Never);
    assert_eq!(held.key(&start.after(&env, 0), &cmd).as_deref(), Ok("k1"));
    assert_eq!(held.key(&start.after(&env, 30), &cmd).as_deref(), Ok("k1"));
    assert_eq!(held.key(&start.after(&env, 61), &cmd).as_deref(), Ok("k2"));
    assert_eq!(dir.runs("runs"), 2);
}

/// A renew_command the answer names runs in place of the first command.
#[test]
fn an_answers_renew_command_renews_it() {
    let first =
        r#"printf '%s' '{"key": "first", "expires_in": 120, "renew_command": "echo renewed"}'"#;
    let (env, start, mut held) = (env(), Start::now(), Held::Never);
    assert_eq!(
        held.key(&start.after(&env, 0), first).as_deref(),
        Ok("first")
    );
    let renewed = held.key(&start.after(&env, 61), first);
    assert_eq!(renewed.as_deref(), Ok("renewed"));
}

/// A command that failed (a vault still locked when the conversation
/// started) is tried again once a while has passed, not at every ask and
/// not never.
#[test]
fn a_failed_first_run_is_tried_again_after_a_while() {
    let dir = Scratch::new("keyrenew-first");
    let unlocked = dir.path("unlocked");
    let cmd = format!(
        "{}; test -e '{}' && echo k",
        dir.mark("runs"),
        unlocked.display()
    );
    let (env, start, mut held) = (env(), Start::now(), Held::Never);
    let first = held.key(&start.after(&env, 0), &cmd);
    assert!(matches!(first, Err(KeyFailure::Exit { .. })), "{first:?}");
    let soon = held.key(&start.after(&env, 5), &cmd);
    assert!(matches!(soon, Err(KeyFailure::Exit { .. })), "{soon:?}");
    assert_eq!(dir.runs("runs"), 1, "tried again too soon");
    std::fs::write(&unlocked, "").unwrap();
    assert_eq!(held.key(&start.after(&env, 11), &cmd).as_deref(), Ok("k"));
    assert_eq!(dir.runs("runs"), 2);
}

/// A failure's wait counts from when its run ended: a command that hangs
/// until the timeout is not run again at the next ask.
#[test]
fn a_slow_failure_waits_from_when_its_run_ended() {
    let dir = Scratch::new("keyretry-slow");
    let cmd = format!("{}; sleep 1; exit 3", dir.mark("runs"));
    let (env, start, mut held) = (env(), Start::now(), Held::Never);
    let first = held.key(&start.after(&env, 0), &cmd);
    assert!(matches!(first, Err(KeyFailure::Exit { .. })), "{first:?}");
    let again = held.key(&start.after(&env, 10), &cmd);
    assert!(matches!(again, Err(KeyFailure::Exit { .. })), "{again:?}");
    assert_eq!(dir.runs("runs"), 1, "run again before its wait was over");
}

/// A run stopped at its timeout stops `sh` alone, and what it started may
/// run on with the output open (a vault that hangs). No new run starts
/// beside it, however long ago the last one ended: a hung command never
/// piles up copies of itself. Once the last of it ends, the next ask runs.
#[test]
fn no_run_starts_while_a_stopped_runs_leftovers_hold_its_output() {
    let dir = Scratch::new("keyretry-left");
    let release = dir.path("release");
    let cmd = format!(
        "{}; while [ ! -e '{}' ]; do sleep 0.05; done | cat",
        dir.mark("runs"),
        release.display()
    );
    let (env, start, mut held) = (env(), Start::now(), Held::Never);
    let quick = Runner {
        timeout: Duration::from_millis(300),
        ..start.after(&env, 0)
    };
    let first = held.key(&quick, &cmd);
    assert!(matches!(first, Err(KeyFailure::Timeout(_))), "{first:?}");
    let later = held.key(&start.after(&env, 60), &cmd);
    assert!(matches!(later, Err(KeyFailure::Timeout(_))), "{later:?}");
    assert_eq!(
        dir.runs("runs"),
        1,
        "a run started beside the last one's leftovers"
    );
    std::fs::write(&release, "").unwrap();
    let waiting = Instant::now();
    while dir.runs("runs") < 2 {
        assert!(
            waiting.elapsed() < Duration::from_secs(10),
            "the leftovers ended, but no run started"
        );
        let _ = held.key(&start.after(&env, 60), &cmd);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A key is checked against the time its run ENDED: a command slow enough
/// that the key it prints expired while it ran is refused.
#[test]
fn a_key_that_expired_while_its_command_ran_is_refused() {
    let cmd = r#"sleep 2; printf '%s' '{"key": "k", "expires_in": 1}'"#;
    let (env, start, mut held) = (env(), Start::now(), Held::Never);
    let got = held.key(&start.after(&env, 0), cmd);
    assert!(matches!(got, Err(KeyFailure::ExpiredAlready(_))), "{got:?}");
}

/// A renewal that hangs past the key's expiry does not hand the old key
/// out: it expired while the renewal ran.
#[test]
fn a_renewal_that_outlasts_the_key_answers_why_not_the_old_key() {
    let renew = "sleep 2; exit 9";
    let answer = format!(r#"{{"key": "first", "expires_in": 120, "renew_command": "{renew}"}}"#);
    let cmd = format!("printf '%s' '{answer}'");
    let (env, start, mut held) = (env(), Start::now(), Held::Never);
    assert_eq!(
        held.key(&start.after(&env, 0), &cmd).as_deref(),
        Ok("first")
    );
    let renewed = held.key(&start.after(&env, 119), &cmd);
    assert!(
        matches!(renewed, Err(KeyFailure::Expired(_))),
        "{renewed:?}"
    );
}

/// A failure waits on the monotonic clock: the wall clock set back an hour
/// (a correction, a machine waking) does not hold the next run back.
#[test]
fn a_wall_clock_set_back_does_not_stretch_a_failures_wait() {
    let dir = Scratch::new("keyretry-clock");
    let cmd = format!("{}; exit 3", dir.mark("runs"));
    let (env, start, mut held) = (env(), Start::now(), Held::Never);
    let first = held.key(&start.at(&env, 3_600, 0), &cmd);
    assert!(matches!(first, Err(KeyFailure::Exit { .. })), "{first:?}");
    let again = held.key(&start.at(&env, 0, 11), &cmd);
    assert!(matches!(again, Err(KeyFailure::Exit { .. })), "{again:?}");
    assert_eq!(dir.runs("runs"), 2, "the wait followed the wall clock");
}

/// Asking why there is no key runs nothing: it is what the last run left,
/// even once that run's wait is over.
#[test]
fn why_none_reports_the_last_run_and_runs_nothing() {
    let dir = Scratch::new("keywhy");
    let cmd = format!("{}; exit 3", dir.mark("runs"));
    let (env, start, mut held) = (env(), Start::now(), Held::Never);
    assert!(held.why_none(&start.after(&env, 0)).is_none());
    let first = held.key(&start.after(&env, 0), &cmd);
    let why = held.why_none(&start.after(&env, 60));
    assert_eq!(why, first.err());
    assert_eq!(dir.runs("runs"), 1);
}

/// A renewal that fails while the key still works keeps the key, and is not
/// tried again at every ask. Once the key has expired, the command that
/// first printed it runs in the renewal's place; when that fails too, the
/// ask says why there is none: that command's own failure.
#[test]
fn a_failed_renewal_keeps_the_key_until_it_expires_then_says_why() {
    let dir = Scratch::new("keyrenew-failed");
    let renew = format!("{}; echo vault sealed >&2; exit 9", dir.mark("renews"));
    let answer = dir.path("answer.json");
    let json = serde_json::json!({"key": "first", "expires_in": 120, "renew_command": renew});
    std::fs::write(&answer, json.to_string()).unwrap();
    let cmd = format!(
        "if [ -e '{ran}' ]; then echo login needed >&2; exit 4; fi; touch '{ran}'; cat '{answer}'",
        ran = dir.path("ran").display(),
        answer = answer.display()
    );
    let (env, start, mut held) = (env(), Start::now(), Held::Never);
    for secs in [0, 61, 65] {
        let key = held.key(&start.after(&env, secs), &cmd);
        assert_eq!(key.as_deref(), Ok("first"), "at {secs}s");
    }
    assert!(held.why_none(&start.after(&env, 65)).is_none());
    assert_eq!(dir.runs("renews"), 1, "tried again too soon");
    let why = held.key(&start.after(&env, 125), &cmd);
    let Err(KeyFailure::Expired(last)) = &why else {
        panic!("{why:?}");
    };
    assert!(
        matches!(&**last, KeyFailure::Exit { said: Some(s), .. } if s == "login needed"),
        "{last:?}"
    );
    assert_eq!(dir.runs("renews"), 1, "the dead renewal ran again");
}

/// A renew_command that fails for good (a refresh token revoked) does not
/// leave the key dead until a restart: once the key has expired, the
/// command that first printed it fetches a new one. Before it expires the
/// renewal is still asked, as a refresh is quieter than a login.
#[test]
fn an_expired_key_whose_renewal_failed_is_fetched_by_its_first_command() {
    let dir = Scratch::new("keyrenew-fallback");
    let cmd = format!(
        "{}; printf '{{\"key\": \"k%s\", \"expires_in\": 120, \"renew_command\": \"exit 9\"}}' $(wc -l < '{}' | tr -d ' ')",
        dir.mark("runs"),
        dir.path("runs").display()
    );
    let (env, start, mut held) = (env(), Start::now(), Held::Never);
    assert_eq!(held.key(&start.after(&env, 0), &cmd).as_deref(), Ok("k1"));
    assert_eq!(held.key(&start.after(&env, 61), &cmd).as_deref(), Ok("k1"));
    assert_eq!(dir.runs("runs"), 1, "the first command ran before expiry");
    assert_eq!(held.key(&start.after(&env, 125), &cmd).as_deref(), Ok("k2"));
}
