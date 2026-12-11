use std::time::{Duration, Instant};

use haest_core::KeySource;

use super::Keys;
use crate::scratch::Scratch;

/// `pairs` and the process's PATH (so a command finds `sleep` and `cat` the
/// way it would at a real prompt), as a map: commands off.
fn map(pairs: &[(&str, &str)]) -> Keys {
    let path = std::env::var("PATH").unwrap_or_default();
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .chain([("PATH".to_string(), path)])
        .collect()
}

/// The user's environment of a test: [`map`] with commands on.
fn env(pairs: &[(&str, &str)]) -> Keys {
    map(pairs).with_key_commands(true)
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

/// A Claude.ai subscription token is a key like any other: haest's own
/// name wins over the plain one.
#[test]
fn a_claude_ai_token_uses_the_same_lookup_and_command_form() {
    let both = env(&[
        ("HAEST_CLAUDE_CODE_OAUTH_TOKEN", "mine"),
        ("CLAUDE_CODE_OAUTH_TOKEN", "shared"),
    ]);
    assert_eq!(both.key("CLAUDE_CODE_OAUTH_TOKEN").as_deref(), Some("mine"));
    let command = env(&[("CLAUDE_CODE_OAUTH_TOKEN_COMMAND", "printf ' from-cmd\\n'")]);
    assert_eq!(
        command.key("CLAUDE_CODE_OAUTH_TOKEN").as_deref(),
        Some("from-cmd")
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

/// Keys made from a map run nothing until the host says the map is the
/// user's own; a key whose only place is a command says so meanwhile.
#[test]
fn a_map_runs_no_command_until_the_host_turns_commands_on() {
    let dir = Scratch::new("keyoptin");
    let cmd = format!("{}; echo k", dir.mark("runs"));
    let keys = map(&[
        ("ANTHROPIC_API_KEY_COMMAND", &cmd),
        ("ANTHROPIC_API_KEY", "plain"),
        ("OPENAI_API_KEY_COMMAND", &cmd),
    ]);
    assert_eq!(keys.key("OPENAI_API_KEY"), None);
    let why = keys.why_none("OPENAI_API_KEY").expect("a reason");
    assert!(why.contains("OPENAI_API_KEY_COMMAND"), "{why}");
    assert_eq!(keys.key("ANTHROPIC_API_KEY").as_deref(), Some("plain"));
    assert_eq!(dir.runs("runs"), 0, "a command ran");
    let on = keys.with_key_commands(true);
    assert_eq!(on.key("OPENAI_API_KEY").as_deref(), Some("k"));
    assert_eq!(dir.runs("runs"), 1);
}

/// With commands off, a `_COMMAND` place that is set still answers, with
/// why there is no key: a later place (a key another program bills) never
/// stands in for the one the user set for haest.
#[test]
fn a_set_command_place_with_commands_off_fails_closed() {
    let keys = map(&[
        ("HAEST_ANTHROPIC_API_KEY_COMMAND", "echo own"),
        ("ANTHROPIC_API_KEY", "someone-elses"),
    ]);
    assert_eq!(keys.key("ANTHROPIC_API_KEY"), None);
    let why = keys.why_none("ANTHROPIC_API_KEY").expect("a reason");
    assert!(why.contains("HAEST_ANTHROPIC_API_KEY_COMMAND"), "{why}");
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
    assert!(why.contains("no such entry"), "{why}");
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
    let dir = Scratch::new("keycmd");
    let cmd = format!("{}; echo k", dir.mark("runs"));
    let keys = env(&[("OPENROUTER_API_KEY_COMMAND", &cmd)]);
    let copy = keys.clone();
    for k in [&keys, &copy, &keys] {
        assert_eq!(k.key("OPENROUTER_API_KEY").as_deref(), Some("k"));
    }
    assert_eq!(dir.runs("runs"), 1);
}

/// A command that never ends does not hold the conversation up forever.
#[test]
fn a_command_that_hangs_is_stopped_and_said_so() {
    let keys = env(&[("ANTHROPIC_API_KEY_COMMAND", "sleep 30")])
        .with_command_timeout(Duration::from_millis(200));
    let started = Instant::now();
    assert_eq!(keys.key("ANTHROPIC_API_KEY"), None);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    let why = keys.why_none("ANTHROPIC_API_KEY").expect("a reason");
    assert!(why.contains("ANTHROPIC_API_KEY_COMMAND"), "{why}");
}

/// A timeout too long for the clock is no timeout, not a panic.
#[test]
fn a_timeout_past_what_the_clock_holds_waits_for_the_command() {
    let keys = env(&[("ANTHROPIC_API_KEY_COMMAND", "echo k")]).with_command_timeout(Duration::MAX);
    assert_eq!(keys.key("ANTHROPIC_API_KEY").as_deref(), Some("k"));
}

/// One key's slow command (a vault waiting for a touch) does not hold up
/// another key: each command waits only for itself. The slow one waits for
/// a `release` file the test makes only after the other key answered, so
/// had that key waited for it, the slow one would have timed out first.
#[test]
fn a_slow_command_holds_up_only_its_own_key() {
    let dir = Scratch::new("keyslow");
    let (started, release) = (dir.path("started"), dir.path("release"));
    let slow = format!(
        "touch '{}'; while [ ! -e '{}' ]; do sleep 0.02; done; echo a",
        started.display(),
        release.display()
    );
    let keys = env(&[
        ("ANTHROPIC_API_KEY_COMMAND", &slow),
        ("OPENAI_API_KEY_COMMAND", "echo b"),
    ])
    .with_command_timeout(Duration::from_secs(10));
    let asking = keys.clone();
    let slow_ask = std::thread::spawn(move || asking.key("ANTHROPIC_API_KEY"));
    let waiting = Instant::now();
    while !started.exists() {
        assert!(
            waiting.elapsed() < Duration::from_secs(10),
            "the slow command never started"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(keys.key("OPENAI_API_KEY").as_deref(), Some("b"));
    std::fs::write(&release, "").unwrap();
    assert_eq!(slow_ask.join().unwrap().as_deref(), Some("a"));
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
    let shown = format!("{keys:?}");
    assert!(shown.contains("ANTHROPIC_API_KEY_COMMAND"), "{shown}");
    assert!(!shown.contains("sk-secret"), "{shown}");
}

/// Equal keys answer alike: the same variables with another command timeout,
/// or with commands off, are not equal; a command's earlier answer does not
/// count.
#[test]
fn equal_means_same_variables_timeout_and_commands() {
    let a = env(&[("ANTHROPIC_API_KEY_COMMAND", "echo k")]);
    let b = env(&[("ANTHROPIC_API_KEY_COMMAND", "echo k")]);
    assert!(a.key("ANTHROPIC_API_KEY").is_some());
    assert_eq!(a, b);
    assert_ne!(a, b.clone().with_command_timeout(Duration::from_secs(1)));
    assert_ne!(a, b.with_key_commands(false));
}
