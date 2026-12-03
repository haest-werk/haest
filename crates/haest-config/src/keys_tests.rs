use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use haest_core::KeySource;

use super::Keys;

/// The environment of a test: `pairs` and the process's PATH, so a command
/// finds `sleep` and `cat` the way it would at a real prompt.
fn env(pairs: &[(&str, &str)]) -> Keys {
    let path = std::env::var("PATH").unwrap_or_default();
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .chain([("PATH".to_string(), path)])
        .collect()
}

/// `Keys` crossed threads and `catch_unwind` in 0.10.0, when it was a plain
/// map: a host that relies on that keeps compiling.
#[test]
fn keys_crosses_threads_and_unwinding() {
    fn shareable<T: Send + Sync + std::panic::UnwindSafe + std::panic::RefUnwindSafe>() {}
    shareable::<Keys>();
}

/// A Claude Code beside haest bills `ANTHROPIC_API_KEY`: haest's own name
/// for a key is asked first, so the two never have to share one.
#[test]
fn a_haest_prefixed_variable_wins_over_the_plain_one() {
    let both = env(&[
        ("HAEST_ANTHROPIC_API_KEY", "mine"),
        ("ANTHROPIC_API_KEY", "shared"),
    ]);
    assert_eq!(both.key("ANTHROPIC_API_KEY").as_deref(), Some("mine"));
    let plain = env(&[("ANTHROPIC_API_KEY", "shared")]);
    assert_eq!(plain.key("ANTHROPIC_API_KEY").as_deref(), Some("shared"));
}

/// A name that is haest's already is not prefixed a second time.
#[test]
fn a_haest_name_is_asked_as_it_is() {
    let keys = env(&[
        ("HAEST_HAEST_BROKER_TOKEN", "doubled"),
        ("HAEST_BROKER_TOKEN", "t"),
    ]);
    assert_eq!(keys.key("HAEST_BROKER_TOKEN").as_deref(), Some("t"));
}

/// `<NAME>_COMMAND` is a command whose output is the key (restic's
/// `RESTIC_PASSWORD_COMMAND`): the key never has to sit in the environment.
#[test]
fn a_command_prints_the_key_when_the_variable_is_unset() {
    let keys = env(&[("ANTHROPIC_API_KEY_COMMAND", "printf ' sk-from-cmd\\n'")]);
    assert_eq!(
        keys.key("ANTHROPIC_API_KEY").as_deref(),
        Some("sk-from-cmd")
    );
}

/// Four places, asked in order; the first one that is set answers.
#[test]
fn haest_value_then_haest_command_then_plain_value_then_plain_command() {
    let all = [
        ("HAEST_OPENAI_API_KEY", "1"),
        ("HAEST_OPENAI_API_KEY_COMMAND", "echo 2"),
        ("OPENAI_API_KEY", "3"),
        ("OPENAI_API_KEY_COMMAND", "echo 4"),
    ];
    for skip in 0..all.len() {
        let keys = env(&all[skip..]);
        let want = (skip + 1).to_string();
        assert_eq!(keys.key("OPENAI_API_KEY"), Some(want), "first {skip} unset");
    }
}

/// A command that fails is the answer: haest does not fall through to a
/// plain key that may be another program's, and it says why there is none.
/// The reason names the variable and the command's own complaint, never
/// what it printed (that may be a key).
#[test]
fn a_failed_command_answers_none_and_says_why_without_its_output() {
    let keys = env(&[
        (
            "HAEST_ANTHROPIC_API_KEY_COMMAND",
            "echo sk-half-printed; echo no such entry >&2; exit 3",
        ),
        ("ANTHROPIC_API_KEY", "someone-elses"),
    ]);
    assert_eq!(keys.key("ANTHROPIC_API_KEY"), None);
    let why = keys.why_none("ANTHROPIC_API_KEY").expect("a reason");
    assert!(why.contains("HAEST_ANTHROPIC_API_KEY_COMMAND"), "{why}");
    assert!(why.contains('3') && why.contains("no such entry"), "{why}");
    assert!(!why.contains("sk-half-printed"), "{why}");
}

/// A key that is simply not there has no reason: it is missing.
#[test]
fn a_key_with_no_source_is_missing_without_a_reason() {
    let keys = env(&[("OPENAI_API_KEY", "k")]);
    assert_eq!(keys.why_none("ANTHROPIC_API_KEY"), None);
    assert_eq!(keys.why_none("OPENAI_API_KEY"), None);
}

#[test]
fn a_command_that_prints_nothing_is_a_failure() {
    let keys = env(&[("ANTHROPIC_API_KEY_COMMAND", "true")]);
    assert_eq!(keys.key("ANTHROPIC_API_KEY"), None);
    let why = keys.why_none("ANTHROPIC_API_KEY").expect("a reason");
    assert!(why.contains("ANTHROPIC_API_KEY_COMMAND"), "{why}");
}

/// Every model resolve asks again (a /model switch, each subagent): the
/// command runs once, and its answer serves the process from then on.
#[test]
fn a_command_runs_once_however_often_its_key_is_asked() {
    let dir = std::env::temp_dir().join(format!("haest-keycmd-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("runs");
    let _ = std::fs::remove_file(&log);
    let cmd = format!("echo run >> '{}'; echo k", log.display());
    let keys = env(&[("OPENROUTER_API_KEY_COMMAND", &cmd)]);
    let copy = keys.clone();
    for k in [&keys, &copy, &keys] {
        assert_eq!(k.key("OPENROUTER_API_KEY").as_deref(), Some("k"));
    }
    let runs = std::fs::read_to_string(&log).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(runs.lines().count(), 1, "{runs:?}");
}

/// A command that never ends does not hold the conversation up forever.
#[test]
fn a_command_that_hangs_is_stopped_and_said_so() {
    let keys = env(&[("ANTHROPIC_API_KEY_COMMAND", "sleep 30")])
        .with_command_timeout(Duration::from_millis(200));
    let started = std::time::Instant::now();
    assert_eq!(keys.key("ANTHROPIC_API_KEY"), None);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    let why = keys.why_none("ANTHROPIC_API_KEY").expect("a reason");
    assert!(why.contains("ANTHROPIC_API_KEY_COMMAND"), "{why}");
}

/// The command reads the environment the loader was given, not one of its own.
#[test]
fn a_command_sees_the_loaders_environment() {
    let keys = env(&[
        ("WHICH", "given"),
        ("ANTHROPIC_API_KEY_COMMAND", "printf %s \"$WHICH\""),
    ]);
    assert_eq!(keys.key("ANTHROPIC_API_KEY").as_deref(), Some("given"));
}

/// Debug shows names, never a value or a command's answer.
#[test]
fn debug_shows_names_only_after_a_command_ran() {
    let keys = env(&[("ANTHROPIC_API_KEY_COMMAND", "echo sk-secret")]);
    assert!(keys.key("ANTHROPIC_API_KEY").is_some());
    assert!(!format!("{keys:?}").contains("sk-secret"));
}

/// A clock the test moves: `keys` reads it, `advance(secs)` moves it on.
fn clocked(keys: Keys) -> (Keys, impl Fn(u64)) {
    let at = Arc::new(Mutex::new(SystemTime::now()));
    let read = Arc::clone(&at);
    let keys = keys.with_clock(move || *read.lock().unwrap());
    let advance = move |secs: u64| *at.lock().unwrap() += Duration::from_secs(secs);
    (keys, advance)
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
    let (keys, advance) = clocked(env(&[("ANTHROPIC_API_KEY_COMMAND", &cmd)]));
    assert_eq!(keys.key("ANTHROPIC_API_KEY").as_deref(), Some("k1"));
    advance(30);
    assert_eq!(keys.key("ANTHROPIC_API_KEY").as_deref(), Some("k1"));
    advance(31);
    assert_eq!(keys.key("ANTHROPIC_API_KEY").as_deref(), Some("k2"));
    assert_eq!(log.runs(), 2);
}

/// A renew_command the answer names runs in place of the first command.
#[test]
fn an_answers_renew_command_renews_it() {
    let first =
        r#"printf '%s' '{"key": "first", "expires_in": 120, "renew_command": "echo renewed"}'"#;
    let (keys, advance) = clocked(env(&[("ANTHROPIC_API_KEY_COMMAND", first)]));
    assert_eq!(keys.key("ANTHROPIC_API_KEY").as_deref(), Some("first"));
    advance(61);
    assert_eq!(keys.key("ANTHROPIC_API_KEY").as_deref(), Some("renewed"));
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
    let (keys, advance) = clocked(env(&[("ANTHROPIC_API_KEY_COMMAND", &cmd)]));
    assert_eq!(keys.key("ANTHROPIC_API_KEY").as_deref(), Some("first"));
    advance(61);
    assert_eq!(keys.key("ANTHROPIC_API_KEY").as_deref(), Some("first"));
    advance(4);
    assert_eq!(keys.key("ANTHROPIC_API_KEY").as_deref(), Some("first"));
    assert_eq!(log.runs(), 1, "tried again too soon");
    advance(60);
    assert_eq!(keys.key("ANTHROPIC_API_KEY"), None);
    let why = keys.why_none("ANTHROPIC_API_KEY").expect("a reason");
    assert!(
        why.contains("expired") && why.contains("vault sealed"),
        "{why}"
    );
    assert_eq!(log.runs(), 2);
}
