//! The rules: bare by default, each layer over the one before, a project's
//! file read only when trusted, profiles, garbage refused.

mod examples;
mod handed;
mod hooks;
mod loader;
mod profiles;
mod reference;
mod refused;
mod send;
mod table;
mod typed;
mod wind_down;

use std::{collections::HashMap, path::PathBuf, time::Duration};

use haest_core::{error::report, fs::MemFs};
use haest_settings::Settings;

use super::*;

const HOME: &str = "/h";
const USER_FILE: &str = "/h/.config/haest/config.toml";

fn files(files: &[(&str, &str)]) -> MemFs {
    MemFs::from_files(files.iter().map(|(p, t)| (*p, t.as_bytes())))
}

fn owned(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    owned(pairs).into_iter().collect()
}

/// Everything the `haest` command loads in `cwd`, with these files, variables
/// (`HOME` is /h) and flags.
async fn run(
    cwd: &str,
    fs: &[(&str, &str)],
    env: &[(&str, &str)],
    flags: &[(&str, &str)],
) -> Result<Loaded, ConfigError> {
    let env = vars(&[&[("HOME", HOME)], env].concat());
    Loader::standard(Settings::bare(cwd, HOME), env, flags.iter().copied())
        .load(&files(fs))
        .await
}

async fn settings(env: &[(&str, &str)], flags: &[(&str, &str)]) -> Settings {
    run("/w", &[], env, flags).await.unwrap().config.settings
}

#[tokio::test]
async fn nothing_set_is_bare_haest_and_says_so() {
    let r = run("/w", &[], &[], &[]).await.unwrap();
    assert_eq!(r.config, Config::bare("/w", HOME));
    assert_eq!(r.resolved.source("tools"), Source::Default);
    assert!(!r.resolved.trusted && r.notes.is_empty());
}

#[tokio::test]
async fn each_layer_beats_the_one_before_and_says_where_a_value_came_from() {
    let file = r#"tools = ["read", "bash"]
model = "a:file"
effort = "low""#;
    let files = [(USER_FILE, file)];
    let r = run(
        "/w",
        &files,
        &[("HAEST_MODEL", "a:env")],
        &[("effort", "high")],
    )
    .await
    .unwrap();
    let s = &r.config.settings;
    assert_eq!(s.tools.words(), ["read", "bash"]);
    assert_eq!(s.model_spec, "a:env");
    assert_eq!(s.effort, Some(haest_core::Effort::High));
    let src = |k: &str| r.resolved.source(k).to_string();
    assert_eq!(src("tools"), USER_FILE);
    assert_eq!(src("model"), "HAEST_MODEL");
    assert_eq!(src("effort"), "--effort");
    assert_eq!(src("max_turn_usd"), "default");
}

#[tokio::test]
async fn a_projects_file_is_read_only_inside_a_trusted_dir() {
    let project = ("/w/app/.haest/config.toml", "tools = \"all\"");
    let untrusted = run("/w/app/src", &[project], &[], &[]).await.unwrap();
    assert!(untrusted.config.settings.tools.is_empty());
    assert!(matches!(
        untrusted.resolved.project_file,
        ProjectFile::Untrusted(_)
    ));
    assert_eq!(untrusted.notes.len(), 1);

    let trust = (USER_FILE, "trusted_dirs = [\"/w\"]");
    let trusted = run("/w/app/src", &[project, trust], &[], &[])
        .await
        .unwrap();
    assert_eq!(
        trusted.config.settings.tools,
        haest_settings::BuiltinTools::ALL
    );
    assert!(trusted.resolved.trusted);
    let by_flag = run("/w/app", &[project], &[], &[("trusted_dirs", ".")])
        .await
        .unwrap();
    assert!(matches!(
        by_flag.resolved.project_file,
        ProjectFile::Read(_)
    ));
}

#[tokio::test]
async fn a_project_can_not_trust_itself_or_say_where_the_config_lives() {
    let trust = (USER_FILE, "trusted_dirs = [\"/w\"]");
    for body in ["trusted_dirs = [\"/\"]", "config_dir = \"/x\""] {
        let project = ("/w/.haest/config.toml", body);
        let err = run("/w", &[project, trust], &[], &[]).await.unwrap_err();
        let in_project = Source::File(project.0.into());
        let key = body.split(' ').next().unwrap();
        assert!(matches!(&err, ConfigError::Invalid { .. }), "{err:?}");
        assert_eq!(refused(&err), Some((&in_project, key)), "{err}");
    }
}

#[tokio::test]
async fn a_files_profile_table_adds_to_the_built_in_and_env_and_flags_still_win() {
    let file = r#"profile = "claude"
[profiles.claude]
tools = ["read"]
[profiles.review]
tools = ["read", "grep"]"#;
    let files = [(USER_FILE, file)];
    let r = run("/w", &files, &[("HAEST_MCP", "off")], &[])
        .await
        .unwrap();
    assert_eq!(r.config.settings.tools.words(), ["read"]);
    assert!(r.config.settings.agents && !r.config.mcp);
    assert_eq!(r.resolved.source("tools").to_string(), "profile claude");

    let review = run("/w", &files, &[("HAEST_PROFILE", "review")], &[])
        .await
        .unwrap();
    assert_eq!(review.config.settings.tools.words(), ["read", "grep"]);
    assert!(!review.config.settings.agents);

    let err = run("/w", &files, &[], &[("profile", "nope")])
        .await
        .unwrap_err();
    let ConfigError::UnknownProfile { name, known } = err else {
        panic!("{err}");
    };
    // Each profile once: the file's [profiles.claude] adds to the built-in one.
    let known: Vec<&str> = known.iter().map(String::as_str).collect();
    assert_eq!(
        (name.as_str(), known),
        ("nope", vec!["claude", "full", "freehand", "review"])
    );
}

#[tokio::test]
async fn freehand_hands_the_model_bash_and_a_short_prompt_whatever_the_users_file_says() {
    let file = r#"tools = ["read", "write", "bash"]
code = true
agents = true
image = true
mcp = true
mods = true
project_mods = true
context = ["agents", "claude"]
skills = ["claude"]
anvil = ["choice"]
web_search = "native"
workspace = "sandbox"
history_file = false
meter = false
monitor = true
tool_guidance = true"#;
    let r = run("/w", &[(USER_FILE, file)], &[], &[("profile", "freehand")])
        .await
        .unwrap();
    let s = &r.config.settings;
    assert!(
        s.history_file && s.meter,
        "the paper's editable history and meter"
    );
    assert_eq!(s.tools.words(), ["bash"]);
    assert!(!s.code && !s.agents && !s.image && !s.mods && !s.project_mods);
    // Monitor comes with Bash's word; the guide lines change the prompt.
    assert!(!s.monitor && !s.tool_guidance);
    assert!(!r.config.mcp);
    for (key, words) in [
        ("context", s.context.words()),
        ("skills", s.skills.words()),
        ("anvil", s.anvil.words()),
    ] {
        assert!(words.is_empty(), "{key}: {words:?}");
    }
    assert_eq!(s.web_search, None);
    assert_eq!(s.workspace, haest_core::workspace::WorkspaceMode::Real);
    // Its own identity, short: the paper's prompt was about 200 words.
    let identity = s.system_prompt.as_deref().unwrap_or_default();
    let words = identity.split_whitespace().count();
    assert!(words > 0 && words <= 200, "{words} words: {identity}");
    // The paper's Freehand caps no turn and compacts at the window's 80% only;
    // the conversation's budget and the repeat guard keep the bare defaults.
    let bare = Settings::bare("/w", HOME);
    let turn = s.turn_caps_for(1_000_000);
    let uncapped = (
        turn.max_turn_steps,
        turn.max_turn_usd,
        turn.max_turn_time,
        turn.max_turn_tokens,
        turn.max_request_tokens,
    );
    assert_eq!(uncapped, (0, 0.0, Duration::ZERO, 0, 0));
    assert_eq!(s.caps.compact_at, 0);
    assert_eq!(s.conversation_caps(), bare.conversation_caps());
    assert_eq!(s.caps.max_repeats, bare.caps.max_repeats);
    assert_eq!(s.max_agent_turns, bare.max_agent_turns);
}

type Pairs = &'static [(&'static str, &'static str)];

/// Where a refused setting was given and which it was, from an unknown or
/// an invalid setting's error; None for any other.
fn refused(err: &ConfigError) -> Option<(&Source, &str)> {
    match err {
        ConfigError::UnknownSetting { at, key } | ConfigError::Invalid { at, key, .. } => {
            Some((at, key))
        }
        _ => None,
    }
}

fn file(path: &str) -> Source {
    Source::File(path.into())
}

#[tokio::test]
async fn lists_take_all_none_and_any_order_and_come_out_in_one() {
    let tools =
        |raw: &'static str| async move { settings(&[("HAEST_TOOLS", raw)], &[]).await.tools };
    assert_eq!(tools("bash, read,read").await.words(), ["read", "bash"]);
    assert_eq!(tools("all").await, haest_settings::BuiltinTools::ALL);
    assert!(tools("none").await.is_empty());
    let files = [(USER_FILE, "tools = \"all\"")];
    let flags = [("tools", "")];
    let r = run("/w", &files, &[], &flags).await.unwrap();
    assert!(r.config.settings.tools.is_empty());
}

/// `anvil` names each kind: `all` would teach the kinds a later haest adds,
/// which the program drawing the blocks may not answer.
#[tokio::test]
async fn anvil_takes_its_kinds_by_name_and_refuses_all() {
    let kinds = settings(&[("HAEST_ANVIL", "input, choice")], &[])
        .await
        .anvil;
    assert_eq!(kinds.words(), ["choice", "input"]);
    assert!(settings(&[], &[("anvil", "none")]).await.anvil.is_empty());
    for (env, flags) in [
        (&[("HAEST_ANVIL", "all")][..], &[][..]),
        (&[], &[("anvil", "choice,all")][..]),
    ] {
        let err = run("/w", &[], env, flags).await.unwrap_err();
        assert!(
            refused(&err).is_some_and(|(_, key)| key == "anvil"),
            "{err}"
        );
    }
    let file = [(USER_FILE, "anvil = [\"all\"]")];
    let err = run("/w", &file, &[], &[]).await.unwrap_err();
    assert!(
        refused(&err).is_some_and(|(_, key)| key == "anvil"),
        "{err}"
    );
}

#[tokio::test]
async fn the_config_dir_comes_from_the_environment_before_any_file_is_read() {
    let files = [("/c/config.toml", "tools = [\"read\"]")];
    let s = run("/w", &files, &[("HAEST_CONFIG_DIR", "/c")], &[])
        .await
        .unwrap()
        .config
        .settings;
    assert_eq!(s.tools.words(), ["read"]);
    assert_eq!(s.config_dir, PathBuf::from("/c"));
    let xdg = settings(&[("XDG_CONFIG_HOME", "/x"), ("XDG_DATA_HOME", "/y")], &[]).await;
    assert_eq!(
        (xdg.config_dir, xdg.data_dir),
        (PathBuf::from("/x/haest"), PathBuf::from("/y/haest"))
    );
}

#[tokio::test]
async fn a_relative_or_home_dir_is_made_absolute_from_where_haest_works() {
    let files = [("/w/c/config.toml", "tools = [\"read\"]")];
    let env = [("HAEST_CONFIG_DIR", "c"), ("HAEST_DATA_DIR", "~/d")];
    let s = run("/w", &files, &env, &[]).await.unwrap().config.settings;
    assert_eq!(s.tools.words(), ["read"]);
    assert_eq!(
        (s.config_dir, s.data_dir),
        (PathBuf::from("/w/c"), PathBuf::from("/h/d"))
    );
}
