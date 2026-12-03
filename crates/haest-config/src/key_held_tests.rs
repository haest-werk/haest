use std::{
    collections::BTreeMap,
    time::{Duration, SystemTime},
};

use super::{Held, Runner};
use crate::{key_command::DEFAULT_TIMEOUT, key_failure::KeyFailure, scratch::Scratch};

/// The environment a command runs in: the process's PATH, so it finds
/// `printf`, `wc` and `tr` the way it would at a real prompt.
fn env() -> BTreeMap<String, String> {
    let path = std::env::var("PATH").unwrap_or_default();
    BTreeMap::from([("PATH".to_string(), path)])
}

/// A run `secs` seconds after `start`.
fn at(env: &BTreeMap<String, String>, start: SystemTime, secs: u64) -> Runner<'_> {
    Runner {
        env,
        timeout: DEFAULT_TIMEOUT,
        now: start + Duration::from_secs(secs),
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
    let (env, start) = (env(), SystemTime::now());
    let mut held = Held::fetch(&at(&env, start, 0), &cmd);
    assert_eq!(held.key(&at(&env, start, 30), &cmd).as_deref(), Ok("k1"));
    assert_eq!(held.key(&at(&env, start, 61), &cmd).as_deref(), Ok("k2"));
    assert_eq!(dir.runs("runs"), 2);
}

/// A renew_command the answer names runs in place of the first command.
#[test]
fn an_answers_renew_command_renews_it() {
    let first =
        r#"printf '%s' '{"key": "first", "expires_in": 120, "renew_command": "echo renewed"}'"#;
    let (env, start) = (env(), SystemTime::now());
    let mut held = Held::fetch(&at(&env, start, 0), first);
    assert_eq!(held.key(&at(&env, start, 0), first).as_deref(), Ok("first"));
    assert_eq!(
        held.key(&at(&env, start, 61), first).as_deref(),
        Ok("renewed")
    );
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
    let (env, start) = (env(), SystemTime::now());
    let mut held = Held::fetch(&at(&env, start, 0), &cmd);
    let first = held.key(&at(&env, start, 5), &cmd);
    assert!(matches!(first, Err(KeyFailure::Exit { .. })), "{first:?}");
    assert_eq!(dir.runs("runs"), 1, "tried again too soon");
    std::fs::write(&unlocked, "").unwrap();
    assert_eq!(held.key(&at(&env, start, 11), &cmd).as_deref(), Ok("k"));
    assert_eq!(dir.runs("runs"), 2);
}

/// A renewal that fails while the key still works keeps the key, and is not
/// tried again at every ask; once the key has expired, the ask says why
/// there is none: the renewal's own failure.
#[test]
fn a_failed_renewal_keeps_the_key_until_it_expires_then_says_why() {
    let dir = Scratch::new("keyrenew-failed");
    let renew = format!("{}; echo vault sealed >&2; exit 9", dir.mark("runs"));
    let answer = format!(r#"{{"key": "first", "expires_in": 120, "renew_command": "{renew}"}}"#);
    let cmd = format!("printf '%s' '{answer}'");
    let (env, start) = (env(), SystemTime::now());
    let mut held = Held::fetch(&at(&env, start, 0), &cmd);
    assert_eq!(held.key(&at(&env, start, 61), &cmd).as_deref(), Ok("first"));
    assert_eq!(held.key(&at(&env, start, 65), &cmd).as_deref(), Ok("first"));
    assert_eq!(dir.runs("runs"), 1, "tried again too soon");
    let why = held.key(&at(&env, start, 125), &cmd);
    let Err(KeyFailure::Expired(renewal)) = &why else {
        panic!("{why:?}");
    };
    assert!(
        matches!(&**renewal, KeyFailure::Exit { said: Some(s), .. } if s == "vault sealed"),
        "{renewal:?}"
    );
    assert_eq!(dir.runs("runs"), 2);
}
