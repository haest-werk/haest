use std::{
    collections::BTreeMap,
    time::{Duration, SystemTime},
};

use super::{Held, Runner};
use crate::key_command::DEFAULT_TIMEOUT;

const VAR: &str = "ANTHROPIC_API_KEY_COMMAND";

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

/// A scratch file a command appends a line to on every run.
struct RunLog(std::path::PathBuf);

impl RunLog {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("haest-keyrenew-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("runs");
        let _ = std::fs::remove_file(&log);
        Self(log)
    }

    fn append(&self) -> String {
        format!("echo run >> '{}'", self.0.display())
    }

    fn runs(&self) -> usize {
        std::fs::read_to_string(&self.0).map_or(0, |s| s.lines().count())
    }
}

/// With no renew_command, renewing is running the same command again
/// (AWS's credential_process, kubectl's exec plugins): a minute before the
/// key expires, the next ask gets a fresh one.
#[test]
fn a_key_about_to_expire_is_renewed_by_running_its_command_again() {
    let log = RunLog::new("same");
    let cmd = format!(
        "{}; printf '{{\"key\": \"k%s\", \"expires_in\": 120}}' $(wc -l < '{}' | tr -d ' ')",
        log.append(),
        log.0.display()
    );
    let (env, start) = (env(), SystemTime::now());
    let mut held = Held::fetch(&at(&env, start, 0), VAR, &cmd);
    assert_eq!(
        held.key(&at(&env, start, 30), VAR, &cmd).as_deref(),
        Ok("k1")
    );
    assert_eq!(
        held.key(&at(&env, start, 61), VAR, &cmd).as_deref(),
        Ok("k2")
    );
    assert_eq!(log.runs(), 2);
}

/// A renew_command the answer names runs in place of the first command.
#[test]
fn an_answers_renew_command_renews_it() {
    let first =
        r#"printf '%s' '{"key": "first", "expires_in": 120, "renew_command": "echo renewed"}'"#;
    let (env, start) = (env(), SystemTime::now());
    let mut held = Held::fetch(&at(&env, start, 0), VAR, first);
    assert_eq!(
        held.key(&at(&env, start, 0), VAR, first).as_deref(),
        Ok("first")
    );
    assert_eq!(
        held.key(&at(&env, start, 61), VAR, first).as_deref(),
        Ok("renewed")
    );
}

/// A renewal that fails while the key still works keeps the key, and is not
/// tried again at every ask; once the key has expired, the ask says why
/// there is none.
#[test]
fn a_failed_renewal_keeps_the_key_until_it_expires_then_says_why() {
    let log = RunLog::new("failed");
    let renew = format!("{}; echo vault sealed >&2; exit 9", log.append());
    let answer = format!(r#"{{"key": "first", "expires_in": 120, "renew_command": "{renew}"}}"#);
    let cmd = format!("printf '%s' '{answer}'");
    let (env, start) = (env(), SystemTime::now());
    let mut held = Held::fetch(&at(&env, start, 0), VAR, &cmd);
    assert_eq!(
        held.key(&at(&env, start, 61), VAR, &cmd).as_deref(),
        Ok("first")
    );
    assert_eq!(
        held.key(&at(&env, start, 65), VAR, &cmd).as_deref(),
        Ok("first")
    );
    assert_eq!(log.runs(), 1, "tried again too soon");
    let why = held
        .key(&at(&env, start, 125), VAR, &cmd)
        .expect_err("expired");
    assert!(
        why.contains("expired") && why.contains("vault sealed"),
        "{why}"
    );
    assert_eq!(log.runs(), 2);
}
