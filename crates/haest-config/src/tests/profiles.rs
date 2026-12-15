//! The built-in profiles: what each sets, and what a config file's table of
//! the same name does to one.

use std::{collections::BTreeSet, time::Duration};

use haest_core::{ThinkingDisplay, WorkspaceMode};
use haest_settings::{AnvilKinds, BuiltinTools};

use super::*;
use crate::profiles::BUILTIN;

#[test]
fn a_built_in_profile_sets_only_what_a_profile_may() {
    for profile in BUILTIN {
        let name = profile.name;
        for (key, raw) in profile.entries() {
            let def = registry::find(key).unwrap_or_else(|| panic!("{name}: {key}"));
            assert!(def.profile_may_set(), "{name}: {key}");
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
    // An opt-in switch, so on here (D22's exception for this profile).
    assert!(c.settings.clamp_max_tokens);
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

/// The keys `loaded` took from the built-in profile `name`.
fn from_builtin(loaded: &Loaded, name: &str) -> BTreeSet<String> {
    let from = Source::BuiltinProfile(name.into());
    let sources = &loaded.resolved.sources;
    let keys = sources.iter().filter(|(_, s)| **s == from);
    keys.map(|(key, _)| key.clone()).collect()
}

/// `full` is everything `claude` sets, plus every ANVIL kind (each one
/// haest's own terminal asks: a kind haest learns later is a decision
/// here) and the model's thinking text (PLAN.md D89), and nothing more.
/// What a run costs and how it looks stay the user's: the model, the
/// effort and the theme are untouched, and so are the terminal's switches
/// that are on by default, which a profile would win over the user's own
/// file.
#[tokio::test]
async fn the_full_profile_is_claude_with_anvil_and_the_thinking_text() {
    let full = run("/w", &[], &[], &[("profile", "full")]).await.unwrap();
    let every_kind = AnvilKinds::ALL.words().join(",");
    let mut claude = run(
        "/w",
        &[],
        &[],
        &[
            ("profile", "claude"),
            ("anvil", &every_kind),
            ("thinking_display", "summarized"),
        ],
    )
    .await
    .unwrap();
    let mut claude_keys = from_builtin(&claude, "claude");
    claude_keys.extend(["anvil".into(), "thinking_display".into()]);
    assert_eq!(from_builtin(&full, "full"), claude_keys);
    claude.config.profile.clone_from(&full.config.profile);
    assert_eq!(full.config, claude.config);

    let s = &full.config.settings;
    assert_eq!(s.anvil, AnvilKinds::ALL);
    assert_eq!(s.thinking_display, ThinkingDisplay::Summarized);
    // An opt-in switch, so on here too (D22's exception for this profile).
    assert!(s.clamp_max_tokens);
    assert_eq!(full.config.ui, UiMode::Tui);
    for key in [
        "model",
        "effort",
        "theme",
        "spinner",
        "markdown",
        "term_status",
    ] {
        assert_eq!(full.resolved.source(key), Source::Default, "{key}");
    }
}

/// `claude` and `full` cap as Claude Code does (T147, caps-parity.md): no
/// cap on a turn or on one subagent's spend and time (0 is no cap for
/// each), subagents 3 deep and 20 at once. The conversation's budget, the
/// repeat guard and a subagent's model calls keep the bare defaults, and
/// so does every cap in bare.
#[tokio::test]
async fn claude_and_full_cap_as_claude_code_and_keep_the_conversations_budget() {
    let bare = Settings::bare("/w", HOME);
    for name in ["claude", "full"] {
        let r = run("/w", &[], &[], &[("profile", name)]).await.unwrap();
        let s = &r.config.settings;
        let turn = s.turn_caps_for(1_000_000);
        let uncapped = (
            turn.max_turn_steps,
            turn.max_turn_usd,
            turn.max_turn_time,
            turn.max_turn_tokens,
            turn.max_request_tokens,
            s.max_agent_turns,
        );
        assert_eq!(uncapped, (0, 0.0, Duration::ZERO, 0, 0, 0), "{name}");
        let tree = &s.subagents;
        let shape = (tree.max_depth, tree.max_concurrent, tree.usd, tree.time);
        assert_eq!(shape, (3, 20, 0.0, Duration::ZERO), "{name}");
        assert_eq!(tree.steps, bare.subagents.steps, "{name}");
        assert_eq!(s.conversation_caps(), bare.conversation_caps(), "{name}");
        assert_eq!(s.caps.max_repeats, bare.caps.max_repeats, "{name}");
    }
    let r = run("/w", &[], &[], &[]).await.unwrap();
    assert_eq!(r.config.settings.caps, bare.caps);
    assert_eq!(r.config.settings.subagents, bare.subagents);
    assert_eq!(r.config.settings.max_agent_turns, bare.max_agent_turns);
}

/// A config file's `[profiles.full]` adds to the built-in one, as any
/// file's table of a built-in profile does: its keys win, and the
/// built-in's other keys hold, each value saying which set it. So the line
/// the refused thinking summary's remedy names (PLAN.md D81) turns the
/// thinking text off under it, and a `full` of the user's own that a file
/// defined before haest had one now gets every built-in key it does not
/// set. Its `[profiles.claude]` is another profile's table: under `full`
/// only the built-in `claude`'s entries apply.
#[tokio::test]
async fn a_files_full_table_wins_key_by_key_over_the_built_in() {
    let file = "profile = \"full\"\n[profiles.full]\nthinking_display = \"omitted\"\nworkspace = \"sandbox\"\n[profiles.claude]\ntools = [\"read\"]";
    let r = run("/w", &[(USER_FILE, file)], &[], &[]).await.unwrap();
    let s = &r.config.settings;
    assert_eq!(s.thinking_display, ThinkingDisplay::Omitted);
    assert_eq!(s.workspace, WorkspaceMode::Sandbox);
    assert_eq!(s.tools, BuiltinTools::ALL);
    assert_eq!(s.anvil, AnvilKinds::ALL);
    let (table, built_in) = (
        Source::Profile("full".into()),
        Source::BuiltinProfile("full".into()),
    );
    assert_eq!(r.resolved.source("workspace"), table);
    assert_eq!(r.resolved.source("thinking_display"), table);
    assert_eq!(r.resolved.source("tools"), built_in);
}

/// Freehand's tools are Bash, and TaskStop for Bash's background jobs:
/// both come with the `bash` word on the real disk, which gives Bash a job
/// hub, with subagents off (T169; the tools the model is sent are
/// haest-cli's `freehand_hands_the_model_bash_and_task_stop`).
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
    // Monitor comes with Bash's word, and stays off; TaskStop comes with
    // it too, for the jobs. The guide lines change the prompt.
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

/// T168: freehand runs a Bash call in the foreground up to its timeout, as
/// the paper's one shell did: no call yields, whatever the user's file
/// says. The user's other timeouts stay: a table merges key by key.
#[tokio::test]
async fn freehand_never_yields_a_bash_call_and_keeps_the_users_other_timeouts() {
    let file = "[timeouts]\nbash_yield = \"5s\"\nbash = \"3m\"";
    let r = run("/w", &[(USER_FILE, file)], &[], &[("profile", "freehand")])
        .await
        .unwrap();
    let timeouts = &r.config.settings.timeouts;
    assert_eq!(timeouts.bash_yield, None);
    assert_eq!(timeouts.bash, Duration::from_secs(180));
}
