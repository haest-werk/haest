//! The `haest` command's way past each limit: the setting that sets the cap,
//! or the slash command that gets past it (only where a human types them: a
//! parent driving haest over stdio has none). haest's own message says what
//! happened; this is added after it.

use std::fmt::Write as _;

use haest::{
    ThinkingDisplay,
    config::{DEFS, Source},
    core::{caps::ConversationCap, remedy::Limit},
};

/// What the human can do about `limit` here; None for a limit with no way
/// past it. With `slash` false, no slash command is named. `from` is where
/// the limit's setting got its value.
pub(crate) fn remedy(limit: Limit, slash: bool, from: &Source) -> Option<String> {
    Some(match limit {
        Limit::RequestTokens(_) if !slash => format!(
            "A `clear` control starts the conversation over. {}",
            sets_the_cap(limit.setting())
        ),
        Limit::Conversation(_) if !slash => sets_the_cap(limit.setting()),
        Limit::SandboxEdits if !slash => format!(
            "They stay in the sandbox; haest started with --{} real edits the real file system.",
            setting(limit.setting()).flag()
        ),
        Limit::RequestTokens(_) => format!(
            "/compact or /clear makes it smaller. {}",
            sets_the_cap(limit.setting())
        ),
        Limit::Conversation(ConversationCap::Usd(cap)) => {
            format!("Raise it with /budget {}.", cap * 2.0)
        }
        Limit::Conversation(ConversationCap::UnpricedTokens(cap)) => {
            format!("Raise it with /budget tokens {}.", cap * 2)
        }
        Limit::SandboxEdits => format!(
            "The human reviews them with /changes and puts them on disk with /apply, and can relaunch haest with --{} real for the real file system.",
            setting(limit.setting()).flag()
        ),
        Limit::TurnSteps(_)
        | Limit::TurnTime(_)
        | Limit::TurnUsd(_)
        | Limit::TurnTokens(_)
        | Limit::Repeats(_)
        | Limit::AgentTurns(_)
        | Limit::SubagentSteps(_)
        | Limit::SubagentTime(_)
        | Limit::SubagentUsd(_) => sets_the_cap(limit.setting()),
        Limit::ThinkingSummary => asks_for_none(limit.setting(), from),
        _ => return None,
    })
}

/// The thinking display setting `key` asked for a summary the provider
/// refused: how to ask for none so that it holds, given where its value
/// came `from`. A flag wins over a variable, a variable over every file
/// and profile, and a profile over the files' own keys, so a file's line
/// is named only where a file, a profile or the defaults set the value:
/// in that file; under that profile's table in the file whose table set
/// it, since a later file's table wins over an earlier one's (the
/// project's over the user's); or in any config file.
fn asks_for_none(key: &str, from: &Source) -> String {
    let def = setting(key);
    let none = ThinkingDisplay::Omitted;
    let flag = format!("--{} {none}", def.flag());
    let var = format!("{}={none}", def.env());
    let line = file_line(key, none.as_str());
    let how = match from {
        // Only a flag wins over a flag.
        Source::Flag(_) => flag,
        Source::Env(name) => format!("{name}={none} (or {flag})"),
        Source::File(path) => format!("{line} in {} (or {var}, {flag})", path.display()),
        Source::Profile(name) => {
            let table = profile_table(name);
            format!(
                "{line} under {table} in the config file whose {table} sets it (or {var}, {flag})"
            )
        }
        _ => format!("{line} in a config file (or {var}, {flag})"),
    };
    format!("The {key} setting asked for it: {how} asks for none.")
}

/// The line that sets `key` to `value` in a config file.
fn file_line(key: &str, value: &str) -> String {
    format!("{key} = \"{value}\"")
}

/// The header of profile `name`'s table in a config file, whose keys win
/// over the profile's own.
fn profile_table(name: &str) -> String {
    format!("[profiles.{}]", toml_key(name))
}

/// `name` as a TOML key: bare when it may be (letters, digits, `_`, `-`),
/// else a basic string, its quotes, backslashes and control characters
/// escaped (a control character as `\uXXXX`; TOML refuses most of them
/// raw).
fn toml_key(name: &str) -> String {
    let bare = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if !name.is_empty() && name.chars().all(bare) {
        return name.into();
    }
    let mut key = String::from("\"");
    for c in name.chars() {
        match c {
            '"' | '\\' => {
                key.push('\\');
                key.push(c);
            }
            c if c.is_control() => {
                let _ = write!(key, "\\u{:04X}", u32::from(c));
            }
            c => key.push(c),
        }
    }
    key.push('"');
    key
}

fn setting(key: &str) -> &'static haest::config::Def {
    DEFS.iter()
        .find(|d| d.key == key)
        .unwrap_or_else(|| panic!("no setting {key}"))
}

/// The setting `key`, by its name in a config file and its variable.
fn sets_the_cap(key: &str) -> String {
    format!("The {key} setting ({}) sets the cap.", setting(key).env())
}

#[cfg(test)]
mod tests {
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
            let driven =
                remedy(limit, false, &Source::Default).unwrap_or_else(|| panic!("{limit:?}"));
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
                    format!(
                        "{line} under [profiles.review] in the config file whose [profiles.review] sets it"
                    ),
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

    #[test]
    fn the_budget_remedy_raises_the_cap_in_force() {
        let cap = Limit::Conversation(ConversationCap::Usd(5.0));
        let text = remedy(cap, true, &Source::Default).unwrap();
        assert!(text.contains("/budget 10"), "{text}");
    }
}
