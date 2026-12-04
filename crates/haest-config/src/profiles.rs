//! Profiles haest ships. A config file's `[profiles.<name>]` table adds to one of
//! these (its keys win) or defines a new one.

use crate::{
    ConfigError,
    source::Source,
    stack::{Given, Layer, Stack},
};

/// `claude`: everything Claude Code has that haest reads, and Claude Code's
/// way of showing a turn where haest's default differs: the pane at the
/// bottom, the model's thinking, and questions with choices the human may
/// answer in their own words instead (Claude Code's AskUserQuestion). The
/// spinner, markdown and the terminal status are on by default, so they are
/// not here: a profile wins over the user's own file, and would turn one
/// back on. NOT parity: haest does not read Claude Code's agents, commands,
/// hooks, permissions, user or plugin MCP servers, `@` imports, rules,
/// memory or output styles.
const CLAUDE: &[(&str, &str)] = &[
    ("context", "agents,claude"),
    ("skills", "all"),
    ("skill_catalog", "true"),
    ("tools", "all"),
    ("agents", "true"),
    ("web_search", "native"),
    ("mcp", "true"),
    ("workspace", "real"),
    // Claude Code hands its whole environment to what it starts.
    ("env_passthrough", "all"),
    // How Claude Code shows a turn.
    ("ui", "tui"),
    ("thinking_display", "summarized"),
    ("anvil", "choice"),
];

pub(crate) const BUILTIN: &[(&str, &[(&str, &str)])] = &[("claude", CLAUDE)];

pub(crate) fn builtin(name: &str) -> Option<&'static [(&'static str, &'static str)]> {
    BUILTIN.iter().find(|(n, _)| *n == name).map(|(_, p)| *p)
}

/// The profile `name`: the built-in one, then each layer's table of it on top.
pub(crate) fn layer(name: &str, stack: &Stack) -> Result<Layer, ConfigError> {
    let builtin = builtin(name);
    let tables = stack.profile_tables(name);
    if builtin.is_none() && tables.is_empty() {
        // Each once: a file's table may add to a built-in one, or to another file's.
        let mut known: Vec<String> = Vec::new();
        for n in BUILTIN.iter().map(|(n, _)| *n).chain(stack.profile_names()) {
            if !known.iter().any(|k| k == n) {
                known.push(n.into());
            }
        }
        return Err(ConfigError::UnknownProfile {
            name: name.into(),
            known,
        });
    }
    let source = Source::Profile(name.to_string());
    let given = builtin
        .unwrap_or_default()
        .iter()
        .map(|(key, raw)| Given::new(*key, *raw, source.clone()))
        .collect();
    let mut layer = Layer::checked(given)?;
    let tables = tables.into_iter().flatten();
    layer
        .values
        .extend(tables.map(|(def, value)| (*def, value.clone(), source.clone())));
    Ok(layer)
}
