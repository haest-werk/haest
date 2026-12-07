//! The `haest` command's way past each limit: the setting that sets the cap,
//! or the slash command that gets past it (only where a human types them: a
//! parent driving haest over stdio has none). haest's own message says what
//! happened; this is added after it.

use std::fmt::Write as _;

use haest::{
    ErrorKind, ThinkingDisplay,
    config::{DEFS, Source},
    core::{caps::ConversationCap, remedy::Limit},
};

/// What the human can do about a model call that failed this way, said
/// without a slash command (the words are the same where none is typed);
/// None for a kind with nothing to add. The call's own message goes before
/// it, and may name more (OpenRouter's names the key's page).
pub(crate) fn fault(kind: ErrorKind) -> Option<&'static str> {
    Some(match kind {
        ErrorKind::PaymentRequired => {
            "No credit to spend: add credit or raise the key's limit, or use another model."
        }
        ErrorKind::RateLimited => "Rate limited. Try again in a minute.",
        ErrorKind::Overloaded => {
            "The provider is overloaded or down. Try again, or use another model."
        }
        ErrorKind::ContextLength => {
            "The conversation does not fit the model's context window: compact it or start a new one."
        }
        ErrorKind::Unauthorized => {
            "The API key is missing, wrong or revoked: check the key for this provider."
        }
        ErrorKind::Forbidden => {
            "This key may not do that: check its permissions and any guardrail on it."
        }
        ErrorKind::ContentPolicy => {
            "A content filter or the model's policy declined it: rephrase it."
        }
        ErrorKind::Timeout => "The provider did not answer in time. Try again.",
        _ => return None,
    })
}

/// How the human goes on from a turn `limit` stopped, when it is a turn
/// cap: the next message is a new turn under fresh caps. Said by the
/// renderer only, never in the stop's own text, which an agent reads too
/// (a subagent's stop is its parent's result).
pub(crate) fn goes_on(limit: Limit) -> Option<&'static str> {
    matches!(
        limit,
        Limit::TurnSteps(_)
            | Limit::TurnTime(_)
            | Limit::TurnUsd(_)
            | Limit::TurnTokens(_)
            | Limit::Repeats(_)
    )
    .then_some("Post a message to continue; the turn caps reset each turn.")
}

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
/// project's over the user's); under it in any file when no file's table
/// set it, only the built-in profile (`full`); or in any config file.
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
        Source::BuiltinProfile(name) => {
            let table = profile_table(name);
            format!("{line} under {table} in a config file (or {var}, {flag})")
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
mod tests;
