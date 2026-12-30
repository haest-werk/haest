//! Every setting reads into its typed field and reads back out as the same
//! text: what a file says is what `haest settings` shows.

use haest_core::provider::WebSearchEngine;

use super::*;
use crate::value::{check, var_parts};

#[tokio::test]
async fn caps_and_subagents_follow_their_variables() {
    let s = settings(
        &[
            ("HAEST_MAX_REQUEST_TOKENS", "0"),
            ("HAEST_MAX_OUTPUT_TOKENS", "4096"),
            ("HAEST_MAX_TURN_MINUTES", "1.5"),
            ("HAEST_MAX_AGENT_TURNS", "0"),
            ("HAEST_MAX_AGENT_DEPTH", "0"),
            ("HAEST_MAX_SUBAGENTS", "9"),
            ("HAEST_SUBAGENT_USD", "0.25"),
            ("HAEST_SUBAGENT_STEPS", "7"),
            ("HAEST_SUBAGENT_MINUTES", "3"),
        ],
        &[],
    )
    .await;
    assert_eq!(s.turn_caps_for(200_000).max_request_tokens, 0);
    assert_eq!(s.caps.max_output_tokens, Some(4096));
    assert_eq!(
        s.turn_caps_for(200_000).max_turn_time,
        std::time::Duration::from_secs(90)
    );
    assert_eq!(s.max_agent_turns, 0);
    let c = s.subagents;
    assert_eq!(
        (c.max_depth, c.max_concurrent, c.usd, c.steps, c.time),
        (0, 9, 0.25, 7, std::time::Duration::from_secs(180))
    );
}

/// Both wall-clock caps read and write minutes, a fraction too; one too long
/// for a `Duration` is refused as too long, as `keep_warm_minutes` is (one
/// rule for every time setting), and so is a negative one.
#[tokio::test]
async fn the_wall_clock_caps_are_minutes_either_way() {
    let s = settings(
        &[
            ("HAEST_MAX_TURN_MINUTES", "0.5"),
            ("HAEST_SUBAGENT_MINUTES", "2.5"),
        ],
        &[],
    )
    .await;
    assert_eq!(s.caps.max_turn_time, std::time::Duration::from_secs(30));
    assert_eq!(s.subagents.time, std::time::Duration::from_secs(150));
    let mut c = crate::Config::from(s);
    assert_eq!(c.get("max_turn_minutes").as_deref(), Some("0.5"));
    assert_eq!(c.get("subagent_minutes").as_deref(), Some("2.5"));
    let too_long = c.set("max_turn_minutes", "1e300").unwrap_err().to_string();
    assert!(too_long.contains("1e300 minutes is too long"), "{too_long}");
    assert_eq!(c.get("max_turn_minutes").as_deref(), Some("0.5"), "kept");
    assert!(c.set("subagent_minutes", "-1").is_err());
    for key in ["max_turn_minutes", "subagent_minutes"] {
        let text = format!("{key} = 1e300");
        let err = run("/w", &[(USER_FILE, &text)], &[], &[])
            .await
            .unwrap_err();
        assert_eq!(refused(&err), Some((&file(USER_FILE), key)), "{err}");
        assert!(
            err.to_string().contains("1e300 minutes is too long"),
            "{err}"
        );
    }
}

#[tokio::test]
async fn code_web_search_and_switch_words_read_as_asked() {
    let s = settings(
        &[
            ("HAEST_CODE", "on"),
            ("HAEST_CODE_TOOLS", " Bash , mcp__gh__* ,"),
            ("HAEST_WEB_SEARCH", "exa"),
            ("HAEST_APPROVALS", "off"),
            ("HAEST_IMAGE_MODELS", "none"),
        ],
        &[],
    )
    .await;
    assert!(s.code);
    assert_eq!(s.code_tools, ["Bash", "mcp__gh__*"]);
    assert_eq!(s.web_search, Some(WebSearchEngine::Exa));
    assert!(!s.approvals);
    assert_eq!(s.image_models, Some(Vec::new()));
}

#[tokio::test]
async fn compat_reads_the_same_from_a_file_a_variable_and_a_flag() {
    let from_file = run("/w", &[(USER_FILE, r#"compat = "claude-code""#)], &[], &[])
        .await
        .unwrap();
    assert_eq!(
        from_file.config.settings.compat,
        haest_settings::CompatMode::ClaudeCode
    );
    let from_env = settings(&[("HAEST_COMPAT", "claude-code")], &[]).await;
    assert_eq!(from_env.compat, haest_settings::CompatMode::ClaudeCode);
    let from_flag = settings(&[], &[("compat", "claude-code")]).await;
    assert_eq!(from_flag.compat, haest_settings::CompatMode::ClaudeCode);
    let mut config = crate::Config::from(from_flag);
    assert_eq!(config.get("compat").as_deref(), Some("claude-code"));
    config.set("compat", "off").unwrap();
    assert_eq!(config.settings.compat, haest_settings::CompatMode::Off);
    let err = run("/w", &[], &[("HAEST_COMPAT", "claude")], &[])
        .await
        .unwrap_err();
    assert!(err.to_string().contains("claude"), "{err}");
}

/// `theme` is `ansi` unset, and any name a file, the variable or the flag
/// gives: which names a theme is the terminal's to say, so none is refused
/// here.
#[tokio::test]
async fn the_theme_is_ansi_unless_named() {
    let bare = run("/w", &[], &[], &[]).await.unwrap().config;
    assert_eq!(bare.theme, "ansi");
    let from_file = run("/w", &[(USER_FILE, r#"theme = "dracula""#)], &[], &[]);
    assert_eq!(from_file.await.unwrap().config.theme, "dracula");
    let env = [("HAEST_THEME", "Catppuccin Mocha")];
    assert_eq!(
        run("/w", &[], &env, &[]).await.unwrap().config.theme,
        "Catppuccin Mocha"
    );
    let flag = run("/w", &[], &env, &[("theme", "my-own")]).await.unwrap();
    assert_eq!(flag.config.theme, "my-own");
    assert_eq!(flag.config.get("theme").as_deref(), Some("my-own"));
}

/// `spinner`, `markdown`, `term_status` and `wake_on_arrival` are spelled
/// alike, `auto` or `off`: a file that says `off` turns each off, and one
/// that says `false` is refused, naming the setting.
#[tokio::test]
async fn the_terminal_switches_are_auto_or_off() {
    let off =
        "spinner = \"off\"\nmarkdown = \"off\"\nterm_status = \"off\"\nwake_on_arrival = \"off\"";
    let c = run("/w", &[(USER_FILE, off)], &[], &[])
        .await
        .unwrap()
        .config;
    assert_eq!(
        (c.spinner, c.markdown, c.term_status, c.wake_on_arrival),
        (
            Spinner::Off,
            Markdown::Off,
            TermStatus::Off,
            WakeOnArrival::Off
        )
    );
    for key in ["spinner", "markdown", "term_status", "wake_on_arrival"] {
        let text = format!("{key} = false");
        let err = run("/w", &[(USER_FILE, &text)], &[], &[])
            .await
            .unwrap_err();
        assert_eq!(refused(&err), Some((&file(USER_FILE), key)), "{err}");
    }
}

/// Subagent budgets are off unless asked for (D22; Jonas on T46: "not by
/// default"): the registry's examples are not its defaults. Resumes are on
/// everywhere, bare included (T146; Jonas 2026-12-12: "On in bare"), as
/// every other harness continues a subagent that ended.
#[test]
fn subagent_budgets_are_off_and_resumes_on_by_default() {
    let bare = Config::bare("/w", "/h");
    assert_eq!(bare.get("subagent_budgets").as_deref(), Some("off"));
    assert_eq!(bare.get("subagent_resumes").as_deref(), Some("8"));
}

/// `subagent_wake_minutes` is unset by default in every profile, so each
/// subagent's threshold follows its own cache (T154; T148 made it 4m30s),
/// reads minutes with a fraction, and 0 turns the check off.
#[tokio::test]
async fn the_wake_threshold_is_unset_by_default_and_follows_its_variable() {
    use std::time::Duration;

    use haest_core::caps::WakeAfter;
    let bare = Config::bare("/w", "/h");
    assert_eq!(bare.get("subagent_wake_minutes"), None);
    assert_eq!(bare.settings.subagents.wake_after, WakeAfter::FollowsCache);
    let s = settings(&[("HAEST_SUBAGENT_WAKE_MINUTES", "0")], &[]).await;
    assert_eq!(s.subagents.wake_after, WakeAfter::Never);
    let s = settings(&[("HAEST_SUBAGENT_WAKE_MINUTES", "12.5")], &[]).await;
    let twelve = WakeAfter::After(Duration::from_secs(750));
    assert_eq!(s.subagents.wake_after, twelve);
    for profile in ["claude", "full"] {
        let s = settings(&[("HAEST_PROFILE", profile)], &[]).await;
        assert_eq!(s.subagents.wake_after, WakeAfter::FollowsCache, "{profile}");
    }
}

/// `subagent_budgets` takes three words since `main` (T46): a file's
/// `"main"` reads as such, and the `true` or `false` it took before is
/// refused, naming the setting, never read as a word it did not say.
/// `subagent_resumes` follows its variable.
#[tokio::test]
async fn subagent_budgets_take_three_words_and_refuse_the_old_switch() {
    use haest_core::caps::SubagentBudgets;
    let main = "subagent_budgets = \"main\"";
    let env = [("HAEST_SUBAGENT_RESUMES", "2")];
    let c = run("/w", &[(USER_FILE, main)], &env, &[]).await.unwrap();
    let subagents = c.config.settings.subagents;
    assert_eq!(
        (subagents.budgets, subagents.resumes),
        (SubagentBudgets::Main, 2)
    );
    for old in ["true", "false"] {
        let text = format!("subagent_budgets = {old}");
        let err = run("/w", &[(USER_FILE, &text)], &[], &[])
            .await
            .unwrap_err();
        let key = "subagent_budgets";
        assert_eq!(refused(&err), Some((&file(USER_FILE), key)), "{err}");
    }
}

/// Every setting's bare value round-trips, and its example (what the settings
/// reference shows) is a value it takes that is not the bare one.
#[test]
fn every_setting_reads_back_as_the_text_it_was_set_from() {
    let bare = Config::bare("/w", "/h");
    for def in DEFS {
        if let Some(raw) = bare.get(def.key) {
            let mut c = bare.clone();
            c.set(def.key, &raw)
                .unwrap_or_else(|e| panic!("{}: {e}", def.key));
            assert_eq!(c, bare, "{} = {raw}", def.key);
        }
        let raw = check(def, def.example).unwrap_or_else(|e| panic!("{}: {e}", def.key));
        let mut c = bare.clone();
        c.set(def.key, &raw).unwrap();
        assert_ne!(c, bare, "{}: the example {raw} is the bare value", def.key);
        let shown = match def.kind {
            // A variable reads back as its name: its value may be a key.
            Kind::Vars => var_parts(&raw).0,
            _ => raw.as_str(),
        };
        assert_eq!(c.get(def.key).as_deref(), Some(shown), "{}", def.key);
    }
}

#[test]
fn every_word_a_choice_offers_is_one_its_field_takes() {
    for def in DEFS {
        let Kind::Choice(words) = def.kind else {
            continue;
        };
        for word in words {
            let mut c = Config::bare("/w", "/h");
            c.set(def.key, word)
                .unwrap_or_else(|e| panic!("{} = {word}: {e}", def.key));
            assert_eq!(c.get(def.key).as_deref(), Some(*word), "{}", def.key);
        }
    }
}

/// `get` reads back what `set` read; Debug shows where the URL goes and no
/// credential riding in it, and `env` by its names, as `get` gives them.
#[test]
fn debug_shows_no_value_a_secret_may_ride_in() {
    let mut c = Config::bare("/w", "/h");
    let url = "wss://user:s3cret@broker.example/agents?token=t0ken#k3y";
    c.set("broker_url", url).unwrap();
    c.set("env", "GH_TOKEN=gh-v4lue").unwrap();
    assert_eq!(c.get("broker_url").as_deref(), Some(url));
    assert_eq!(c.get("env").as_deref(), Some("GH_TOKEN"));
    let shown = format!("{c:?}");
    for secret in ["s3cret", "t0ken", "k3y", "gh-v4lue"] {
        assert!(!shown.contains(secret), "{secret} in {shown}");
    }
    assert!(shown.contains("broker.example/agents"), "{shown}");
    assert!(shown.contains("GH_TOKEN"), "{shown}");
}

#[test]
fn an_unknown_name_is_refused() {
    let mut c = Config::bare("/w", "/h");
    assert!(c.set("tool", "read").is_err());
    assert_eq!(c.get("tool"), None);
}
