//! Profiles haest ships. A config file's `[profiles.<name>]` table adds to one of
//! these (its keys win) or defines a new one.

use crate::{
    ConfigError,
    source::Source,
    stack::{Given, Layer, Stack},
};

/// Settings a profile sets, by key, each as a config file's value is written.
type Entries = &'static [(&'static str, &'static str)];

/// `claude`: everything Claude Code has that haest reads, and Claude Code's
/// way of drawing a turn at a terminal: the pane at the bottom (PLAN.md D11,
/// D22). `-p`, `--json` and `--stdio` draw lines whatever `ui` says, so a
/// host that drives haest with this profile sees no change. The spinner,
/// markdown and the terminal status are on by default, so they are not
/// here: a profile wins over the user's own file, and would turn one back
/// on. NOT parity: haest does not read Claude Code's agents, commands,
/// hooks, permissions, user or plugin MCP servers, `@` imports, rules,
/// memory or output styles.
const CLAUDE: Entries = &[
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
    // How Claude Code draws a turn at a terminal.
    ("ui", "tui"),
];

/// What `full` adds to `claude`: almost everything haest offers a human at
/// a terminal (PLAN.md D89). ANVIL's every kind, each one haest's own
/// terminal asks; `Front::anvil` in haest-cli turns it off where nothing
/// answers a block (`-p`, `haest acp`, a background session), but not for
/// `--stdio` or `--json`, so a program that drives haest and teaches ANVIL
/// itself must not use this profile. And the model's thinking text, which
/// OpenAI refuses (a 400) to an organization it has not verified, so there
/// an `openai:` run with an effort fails. Not the model, the effort or the
/// theme: what a run costs and how it looks stay the user's. Not the
/// spinner, markdown or the terminal status either: they are on by
/// default, and a profile wins over the user's own file.
const FULL: Entries = &[
    ("anvil", "choice,gallery,input,scale"),
    ("thinking_display", "summarized"),
];

/// Each profile haest ships, by name: the entries it sets, in order.
pub(crate) const BUILTIN: &[(&str, &[Entries])] =
    &[("claude", &[CLAUDE]), ("full", &[CLAUDE, FULL])];

/// Every setting the built-in profile `name` sets, in order; None when
/// haest ships none of that name. It borrows nothing from `name`.
pub(crate) fn builtin(
    name: &str,
) -> Option<impl Iterator<Item = (&'static str, &'static str)> + use<>> {
    let (_, entries) = BUILTIN.iter().find(|(n, _)| *n == name)?;
    Some(entries.iter().copied().flatten().copied())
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
        .into_iter()
        .flatten()
        .map(|(key, raw)| Given::new(key, raw, source.clone()))
        .collect();
    let mut layer = Layer::checked(given)?;
    let tables = tables.into_iter().flatten();
    layer
        .values
        .extend(tables.map(|(def, value)| (*def, value.clone(), source.clone())));
    Ok(layer)
}
