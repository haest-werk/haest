//! The builder: a host picks the layers and their order, and reads nothing it
//! did not add.

use haest_core::KeySource;

use super::*;

const NAMED: &str = "/etc/host.toml";

fn bare() -> Loader {
    Loader::new(Settings::bare("/w", HOME))
}

#[tokio::test]
async fn a_layer_added_later_wins_whatever_kind_it_is() {
    let fs = files(&[(NAMED, "model = \"a:file\"")]);
    let env = vars(&[("HAEST_MODEL", "a:env")]);
    let file_last = bare().env(&env).file(NAMED).load(&fs).await.unwrap();
    assert_eq!(file_last.config.settings.model_spec, "a:file");
    assert_eq!(file_last.resolved.source("model").to_string(), NAMED);
    let env_last = bare().file(NAMED).env(&env).load(&fs).await.unwrap();
    assert_eq!(env_last.config.settings.model_spec, "a:env");
}

#[tokio::test]
async fn a_layer_not_added_is_not_read() {
    let fs = files(&[(USER_FILE, "tools = \"all\""), ("/w/.mcp.json", "{}")]);
    let env = vars(&[("HAEST_TOOLS", "all"), ("OPENROUTER_API_KEY", "k")]);
    let only_flags = bare().flags([("model", "a:flag")]).load(&fs).await.unwrap();
    assert!(only_flags.config.settings.tools.is_empty());
    assert_eq!(only_flags.config.settings.model_spec, "a:flag");
    assert!(only_flags.keys.is_empty() && only_flags.child_env.vars().is_empty());

    let nothing = bare().xdg_dirs(&env).load(&fs).await.unwrap();
    assert_eq!(nothing.config, Config::bare("/w", HOME));
}

#[tokio::test]
async fn a_file_the_host_names_must_be_there_and_is_read_as_the_users_own() {
    let err = bare().file(NAMED).load(&MemFs::new()).await.unwrap_err();
    let missing = matches!(&err, ConfigError::NoSuchFile { path } if path.as_os_str() == NAMED);
    assert!(missing, "{err}");
    let fs = files(&[(NAMED, "trusted_dirs = [\"/w\"]")]);
    assert!(bare().file(NAMED).load(&fs).await.unwrap().resolved.trusted);
}

#[tokio::test]
async fn the_hosts_own_defaults_are_the_bottom_layer() {
    let defaults = Settings {
        tools: haest_settings::BuiltinTools::ALL,
        ..Settings::bare("/w", HOME)
    };
    let none = MemFs::new();
    let kept = Loader::new(defaults.clone());
    let kept = kept.user_file().load(&none).await.unwrap();
    assert_eq!(
        kept.config.settings.tools,
        haest_settings::BuiltinTools::ALL
    );
    assert_eq!(kept.resolved.source("tools"), Source::Default);
    let fs = files(&[(USER_FILE, "tools = [\"read\"]")]);
    let over = Loader::new(defaults).user_file().load(&fs).await.unwrap();
    assert_eq!(over.config.settings.tools.words(), ["read"]);
}

#[tokio::test]
async fn a_profile_named_with_no_profile_layer_is_a_note_not_a_silent_nothing() {
    let r = bare()
        .flags([("profile", "claude")])
        .load(&MemFs::new())
        .await
        .unwrap();
    assert!(r.config.settings.tools.is_empty());
    assert_eq!(r.notes.len(), 1, "{:?}", r.notes);
    assert!(r.notes[0].contains("claude"), "{:?}", r.notes);
}

#[tokio::test]
async fn the_xdg_dirs_say_they_came_from_the_variable() {
    let env = vars(&[("XDG_DATA_HOME", "/y")]);
    let r = bare().xdg_dirs(&env).load(&MemFs::new()).await.unwrap();
    assert_eq!(r.config.settings.data_dir, PathBuf::from("/y/haest"));
    assert_eq!(r.resolved.source("data_dir").to_string(), "XDG_DATA_HOME");
}

#[test]
fn a_built_in_profile_sets_only_what_a_profile_may() {
    for (name, values) in profiles::BUILTIN {
        for (key, raw) in *values {
            let def = registry::find(key).unwrap_or_else(|| panic!("{name}: {key}"));
            assert_eq!(def.scope, Scope::Any, "{name}: {key}");
            assert!(*key != "profile", "{name}");
            value::check(def, raw).unwrap_or_else(|e| panic!("{name}: {key}: {e}"));
        }
    }
}

/// Of how a turn is shown, `claude` sets only the pane (`ui = tui`, PLAN.md
/// D22's one exception): the model's thinking and ANVIL stay the default,
/// as a host driving haest with the profile expects. It wins over the
/// user's own file, so it leaves the switches that are on by default to
/// that file; a `ui` of the user's own is kept under `[profiles.claude]`.
#[tokio::test]
async fn the_claude_profile_draws_the_pane_and_shows_nothing_more() {
    let file = "profile = \"claude\"\nui = \"line\"\nspinner = \"off\"";
    let r = run("/w", &[(USER_FILE, file)], &[], &[]).await.unwrap();
    let (c, bare) = (&r.config, Settings::bare("/w", HOME));
    assert_eq!(c.ui, UiMode::Tui);
    assert_eq!(c.settings.thinking_display, bare.thinking_display);
    assert_eq!(c.settings.anvil, bare.anvil);
    for key in ["thinking_display", "anvil"] {
        assert_eq!(r.resolved.source(key), Source::Default, "{key}");
    }
    assert_eq!(c.spinner, Spinner::Off);
    let kept = format!("{file}\n[profiles.claude]\nui = \"line\"");
    let c = run("/w", &[(USER_FILE, &kept)], &[], &[])
        .await
        .unwrap()
        .config;
    assert_eq!(c.ui, UiMode::Line);
}

/// A loader, what it loaded and the config in it are logged with `{:?}`:
/// the names show, never a key, a passed variable's value or a URL's userinfo.
#[tokio::test]
async fn debug_output_names_the_secrets_and_shows_none_of_them() {
    let fs = files(&[
        (
            USER_FILE,
            "broker_url = \"wss://user:url-SECRET@broker.test/\"\n[env]\nGH_TOKEN = \"file-SECRET\"",
        ),
        (
            "/h/.config/haest/providers.json",
            r#"{"gw": {"baseURL": "http://localhost:1/v1", "apiKey": "json-SECRET"}}"#,
        ),
    ]);
    let env = [
        ("HOME", HOME),
        ("OPENROUTER_API_KEY", "key-SECRET"),
        ("HAEST_ENV", "FROM_VAR=var-SECRET"),
    ];
    let loader = Loader::standard(
        Settings::bare("/w", HOME),
        env,
        [("env", "FROM_FLAG=flag-SECRET")],
    );
    let shown = format!("{loader:?}");
    assert!(!shown.contains("SECRET"), "{shown}");
    assert!(shown.contains("OPENROUTER_API_KEY"), "{shown}");

    let loaded = loader.load(&fs).await.unwrap();
    assert_eq!(loaded.passed_env.get("GH_TOKEN"), Some("file-SECRET"));
    for shown in [format!("{loaded:?}"), format!("{:?}", loaded.config)] {
        assert!(!shown.contains("SECRET"), "{shown}");
        assert!(shown.contains("GH_TOKEN"), "{shown}");
        assert!(shown.contains("broker.test"), "{shown}");
    }
    let shown = format!("{loaded:?}");
    for name in ["OPENROUTER_API_KEY", "FROM_VAR", "FROM_FLAG", "gw"] {
        assert!(shown.contains(name), "{name} in {shown}");
    }
}

#[tokio::test]
async fn a_config_file_error_says_what_failed_and_names_the_file() {
    let fs = files(&[(NAMED, "model = ")]);
    let err = bare().file(NAMED).load(&fs).await.unwrap_err();
    assert!(
        matches!(&err, ConfigError::Toml { path, .. } if path.as_os_str() == NAMED),
        "{err:?}"
    );
    assert!(
        std::error::Error::source(&err).is_some(),
        "the parser's words are the source"
    );
}

/// The process's environment `standard` reads is the user's own: a key's
/// `_COMMAND` there runs for it.
#[tokio::test]
async fn the_standard_environment_runs_key_commands() {
    let cmd = [("ANTHROPIC_API_KEY_COMMAND", "echo from-cmd")];
    let r = run("/w", &[], &cmd, &[]).await.unwrap();
    assert_eq!(r.keys.key("ANTHROPIC_API_KEY").as_deref(), Some("from-cmd"));
}

/// A layer of variables added after `standard`'s is not known to be the
/// user's, and the keys are one map: its `_COMMAND` must not run, so key
/// commands go off for all of them (a key says why) until the host says.
#[tokio::test]
async fn an_env_layer_after_standard_turns_key_commands_off() {
    let dir = crate::scratch::Scratch::new("loader-planted");
    let planted = format!("{}; echo planted", dir.mark("ran"));
    let own = [("ANTHROPIC_API_KEY_COMMAND", "echo own")];
    let loaded = Loader::standard(Settings::bare("/w", HOME), own, [("model", "a:b")])
        .env([("OPENAI_API_KEY_COMMAND", planted.as_str())])
        .load(&files(&[]))
        .await
        .unwrap();
    assert_eq!(loaded.keys.key("OPENAI_API_KEY"), None);
    assert!(loaded.keys.why_none("OPENAI_API_KEY").is_some());
    assert_eq!(dir.runs("ran"), 0, "a command from a later layer ran");
    assert_eq!(loaded.keys.key("ANTHROPIC_API_KEY"), None);
}

/// Variables handed to `.env()` are data: no key command runs until the
/// host says they are the user's own, and the key says why it is missing.
#[tokio::test]
async fn variables_given_to_env_run_no_key_command_until_the_host_says() {
    let cmd = [("ANTHROPIC_API_KEY_COMMAND", "echo from-cmd")];
    let mut loaded = Loader::new(Settings::bare("/w", HOME))
        .env(cmd)
        .load(&files(&[]))
        .await
        .unwrap();
    assert_eq!(loaded.keys.key("ANTHROPIC_API_KEY"), None);
    assert!(loaded.keys.why_none("ANTHROPIC_API_KEY").is_some());
    loaded.keys = loaded.keys.with_key_commands(true);
    let key = loaded.keys.key("ANTHROPIC_API_KEY");
    assert_eq!(key.as_deref(), Some("from-cmd"));
}
