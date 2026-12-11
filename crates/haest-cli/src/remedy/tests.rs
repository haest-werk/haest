//! Each limit's way past it, and the refused summary's advice, put where it
//! says, asking for none.

use haest::{config::Loader, core::fs::MemFs, settings::Settings};

use super::*;

#[test]
fn every_limit_names_a_setting_haest_has() {
    let limits = [
        Limit::TurnSteps(1),
        Limit::TurnTime(std::time::Duration::from_secs(60)),
        Limit::TurnUsd(1.0),
        Limit::TurnTokens(1),
        Limit::Repeats(1),
        Limit::RequestTokens(1),
        Limit::Conversation(ConversationCap::Usd(1.0)),
        Limit::Conversation(ConversationCap::UnpricedTokens(1)),
        Limit::AgentTurns(1),
        Limit::SandboxEdits,
        Limit::SubagentSteps(1),
        Limit::SubagentTime(std::time::Duration::from_secs(60)),
        Limit::SubagentUsd(1.0),
        Limit::ThinkingSummary,
    ];
    for limit in limits {
        assert!(remedy(limit, true, &Source::Default).is_some(), "{limit:?}");
        let driven = remedy(limit, false, &Source::Default).unwrap_or_else(|| panic!("{limit:?}"));
        assert!(
            !driven.contains('/'),
            "no slash command over stdio: {driven}"
        );
    }
}

#[test]
fn a_subagents_cap_points_at_the_subagent_setting_not_the_turns() {
    let text = remedy(Limit::SubagentUsd(0.5), true, &Source::Default).unwrap();
    assert!(text.contains(&setting("subagent_usd").env()), "{text}");
    assert!(!text.contains(&setting("max_turn_usd").env()), "{text}");
}

/// B3: OpenAI's refusal of a reasoning summary says how to stop asking,
/// in the spellings that win over where `summarized` came from: a flag
/// only by the flag; a variable by that variable or the flag; a file at
/// its own path, a profile under its table and the defaults in any
/// config file, each or the variable or the flag. Where the file's line
/// goes holds ([`the_refused_summarys_file_line_asks_for_none`]).
#[test]
fn a_refused_thinking_summary_names_what_wins_over_where_it_was_set() {
    let def = setting("thinking_display");
    let none = ThinkingDisplay::Omitted;
    let line = file_line(def.key, none.as_str());
    let (var, flag) = (
        format!("{}={none}", def.env()),
        format!("--{} {none}", def.flag()),
    );
    let path = "/w/.haest/config.toml";
    let cases = [
        (
            Source::Flag(def.flag()),
            vec![flag.clone()],
            vec![var.clone(), line.clone()],
        ),
        (
            Source::Env(def.env()),
            vec![var.clone(), flag.clone()],
            vec![line.clone()],
        ),
        (
            Source::File(path.into()),
            vec![format!("{line} in {path}"), var.clone(), flag.clone()],
            vec!["[profiles.".into()],
        ),
        (
            Source::Profile("review".into()),
            vec![
                line.clone(),
                "[profiles.review]".into(),
                var.clone(),
                flag.clone(),
            ],
            vec![],
        ),
        (
            Source::BuiltinProfile("full".into()),
            vec![
                line.clone(),
                "[profiles.full]".into(),
                var.clone(),
                flag.clone(),
            ],
            vec![],
        ),
        (
            Source::Default,
            vec![line.clone(), var, flag],
            vec!["[profiles.".into()],
        ),
    ];
    for (from, named, unnamed) in cases {
        for slash in [true, false] {
            let text = remedy(Limit::ThinkingSummary, slash, &from).unwrap();
            for spelled in &named {
                assert!(text.contains(spelled), "{from}: {spelled}: {text}");
            }
            for spelled in &unnamed {
                assert!(!text.contains(spelled), "{from}: {spelled}: {text}");
            }
        }
    }
}

/// What a run asks of the provider with `user` as the user's config
/// file and `project` as the project's, loaded in the `haest` command's
/// order (the user's file, the trusted project's, then the profile)
/// over defaults that ask for `summarized`. The user's file trusts the
/// project; its own keys follow.
async fn shown_with(user: &str, project: &str) -> ThinkingDisplay {
    let user = format!("trusted_dirs = [\"/w\"]\n{user}");
    let files = [
        ("/h/.config/haest/config.toml", user.as_bytes()),
        ("/w/.haest/config.toml", project.as_bytes()),
    ];
    let mut defaults = Settings::bare("/w", "/h");
    defaults.thinking_display = ThinkingDisplay::Summarized;
    let loaded = Loader::new(defaults)
        .user_file()
        .project_file()
        .profile()
        .load(&MemFs::from_files(files))
        .await
        .unwrap_or_else(|e| panic!("{user}\n{project}: {e}"));
    loaded.config.settings.thinking_display
}

/// The line the refused summary's remedy gives a config file, put where
/// it says, asks for none: in the file, over what a layer below it
/// (here the defaults) set; and under the table of a profile that set
/// `summarized` in the file whose table set it, the project's, for a
/// profile named by a bare TOML key and one by a name that is none.
/// Under the same table in the user's file instead, the project's table
/// wins; at the top of the project's file, the profile's value does.
#[tokio::test]
async fn the_refused_summarys_file_line_asks_for_none() {
    let (none, asked) = (ThinkingDisplay::Omitted, ThinkingDisplay::Summarized);
    let line = file_line(Limit::ThinkingSummary.setting(), none.as_str());
    assert_eq!(shown_with(&format!("{line}\n"), "").await, none);
    for name in ["review", "my review"] {
        let (table, user) = (profile_table(name), format!("profile = \"{name}\"\n"));
        let sets = format!("{table}\nthinking_display = \"summarized\"\n");
        let there = format!("{table}\n{line}\n");
        assert_eq!(shown_with(&user, &there).await, none, "{there}");
        let mine = format!("{user}{table}\n{line}\n");
        assert_eq!(shown_with(&mine, &sets).await, asked, "{mine}");
        let atop = format!("{line}\n{sets}");
        assert_eq!(shown_with(&user, &atop).await, asked, "{atop}");
    }
}

/// The built-in `full` asks for `summarized` with no file's table of it:
/// the remedy's line under `[profiles.full]` in the user's own file asks
/// for none.
#[tokio::test]
async fn the_refused_summarys_line_holds_for_a_built_in_profile() {
    let line = file_line(Limit::ThinkingSummary.setting(), "omitted");
    let user = format!("profile = \"full\"\n{}\n{line}\n", profile_table("full"));
    assert_eq!(shown_with(&user, "").await, ThinkingDisplay::Omitted);
}

/// A profile's name may hold what a TOML string must escape: a quote,
/// a backslash, a control character. The table header the remedy
/// writes for it is still TOML, and names that profile: the line under
/// it asks for none.
#[tokio::test]
async fn a_profile_table_holds_for_a_name_toml_must_escape() {
    let name = "a\"b\\c\td\u{1b}e\u{7f}";
    // The same name as a TOML string, written by hand.
    let user = "profile = \"a\\\"b\\\\c\\td\\u001Be\\u007F\"\n";
    let line = file_line(Limit::ThinkingSummary.setting(), "omitted");
    let there = format!("{}\n{line}\n", profile_table(name));
    assert_eq!(
        shown_with(user, &there).await,
        ThinkingDisplay::Omitted,
        "{there}"
    );
}

/// A conversation's remedies know where each setting got its value:
/// `thinking_display` from a profile is changed under that profile's
/// table, where a remedy that knows no source names none.
#[tokio::test]
async fn the_remedies_know_the_profile_that_set_a_setting() {
    let file = "/h/.config/haest/config.toml";
    let text = "profile = \"review\"\n[profiles.review]\nthinking_display = \"summarized\"";
    let fs = MemFs::from_files([(file, text.as_bytes())]);
    let loader = Loader::new(Settings::bare("/w", "/h"))
        .user_file()
        .profile();
    let loaded = loader.load(&fs).await.unwrap();
    let text = remedies(true, loaded.resolved).get(Limit::ThinkingSummary);
    let text = text.unwrap();
    assert!(text.contains("[profiles.review]"), "{text}");
    let bare = remedy(Limit::ThinkingSummary, true, &Source::Default).unwrap();
    assert!(!bare.contains("[profiles."), "{bare}");
}

#[test]
fn the_budget_remedy_raises_the_cap_in_force() {
    let cap = Limit::Conversation(ConversationCap::Usd(5.0));
    let text = remedy(cap, true, &Source::Default).unwrap();
    assert!(text.contains("/budget 10"), "{text}");
}
