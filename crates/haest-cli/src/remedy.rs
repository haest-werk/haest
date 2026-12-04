//! The `haest` command's way past each limit: the setting that sets the cap,
//! or the slash command that gets past it (only where a human types them: a
//! parent driving haest over stdio has none). haest's own message says what
//! happened; this is added after it.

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
/// refused: its value that asks for none, in a file, a variable and a flag.
fn asks_for_none(key: &str, from: &Source) -> String {
    let def = setting(key);
    let none = ThinkingDisplay::Omitted;
    let in_a_file = match in_a_file(key, none.as_str(), from) {
        (None, line) => line,
        (Some(table), line) => format!("{line} under {table} in a config file"),
    };
    format!(
        "The {key} setting asked for it: {in_a_file} ({}={none}, --{} {none}) asks for none.",
        def.env(),
        def.flag()
    )
}

/// How a config file sets `key` to `value` so that it holds, given where
/// its value came `from`: the table the line goes under, if any, and the
/// line. A profile's value wins over the file's own keys, so where a
/// profile set it the line goes under that profile's table, which wins
/// over the profile.
fn in_a_file(key: &str, value: &str, from: &Source) -> (Option<String>, String) {
    let table = match from {
        Source::Profile(name) => Some(format!("[profiles.{}]", toml_key(name))),
        _ => None,
    };
    (table, format!("{key} = \"{value}\""))
}

/// `name` as a TOML key: bare when it may be (letters, digits, `_`, `-`),
/// else quoted.
fn toml_key(name: &str) -> String {
    let bare = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if !name.is_empty() && name.chars().all(bare) {
        name.into()
    } else {
        format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
    }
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
    /// in each spelling the registry gives the setting: its variable, its
    /// flag, and the line a file takes
    /// ([`the_refused_summarys_file_line_asks_for_none`]).
    #[test]
    fn a_refused_thinking_summary_names_the_setting_its_variable_and_its_flag() {
        let def = setting("thinking_display");
        let none = ThinkingDisplay::Omitted;
        for slash in [true, false] {
            let text = remedy(Limit::ThinkingSummary, slash, &Source::Default).unwrap();
            let (_, line) = in_a_file(def.key, none.as_str(), &Source::Default);
            for spelled in [
                line,
                format!("{}={none}", def.env()),
                format!("--{} {none}", def.flag()),
            ] {
                assert!(text.contains(&spelled), "{spelled}: {text}");
            }
        }
    }

    /// The line the refused summary's remedy gives a config file, put there
    /// as it says, asks for none: when the file itself set `summarized`
    /// (here, the defaults the loader starts from), and when a profile did,
    /// whose values win over the file's own keys, so the line goes under
    /// the profile's table: one under a bare TOML key, and one under a name
    /// that is none. The profiles are another file's, as a host's own.
    #[tokio::test]
    async fn the_refused_summarys_file_line_asks_for_none() {
        let key = Limit::ThinkingSummary.setting();
        let (host, file) = ("/etc/host.toml", "/h/.config/haest/config.toml");
        let profiles = "[profiles.review]\nthinking_display = \"summarized\"\n\
                        [profiles.\"my review\"]\nthinking_display = \"summarized\"\n";
        let named = |name: &str| {
            (
                format!("profile = \"{name}\"\n"),
                Source::Profile(name.into()),
            )
        };
        let cases = [
            (String::new(), Source::File(file.into())),
            named("review"),
            named("my review"),
        ];
        for (start, from) in cases {
            let (table, line) = in_a_file(key, ThinkingDisplay::Omitted.as_str(), &from);
            let table = table.map(|t| format!("{t}\n")).unwrap_or_default();
            let text = format!("{start}{table}{line}\n");
            let mut defaults = Settings::bare("/w", "/h");
            defaults.thinking_display = ThinkingDisplay::Summarized;
            let fs = MemFs::from_files([(host, profiles.as_bytes()), (file, text.as_bytes())]);
            let loaded = Loader::new(defaults)
                .file(host)
                .user_file()
                .profile()
                .load(&fs)
                .await
                .unwrap_or_else(|e| panic!("{text}: {e}"));
            let shown = loaded.config.settings.thinking_display;
            assert_eq!(shown, ThinkingDisplay::Omitted, "{text}");
        }
    }

    #[test]
    fn the_budget_remedy_raises_the_cap_in_force() {
        let cap = Limit::Conversation(ConversationCap::Usd(5.0));
        let text = remedy(cap, true, &Source::Default).unwrap();
        assert!(text.contains("/budget 10"), "{text}");
    }
}
