//! Profiles haest ships. A config file's `[profiles.<name>]` table adds to one of
//! these (its keys win) or defines a new one.

use crate::{
    ConfigError,
    source::Source,
    stack::{Given, Layer, Stack},
};

/// A profile's settings before they are checked (stack's `Entries` are
/// a file's table after): each key and its value as a config file writes it.
type RawEntries = &'static [(&'static str, &'static str)];

/// `claude`: everything Claude Code has that haest reads, and Claude Code's
/// way of drawing a turn at a terminal: the pane at the bottom (PLAN.md D11,
/// D22). Its caps are Claude Code's: none on a turn, none on one subagent,
/// its subagent tree's depth and width; the conversation's budget stays.
/// `-p`, `--json` and `--stdio` draw lines whatever `ui` says, so a
/// host that drives haest with this profile sees no change. The spinner,
/// markdown and the terminal status are on by default, so they are not
/// here: a profile wins over the user's own file, and would turn one back
/// on. Nor does one opt a model into the quiet nudge (`[quiet_nudge]`:
/// opt-in, PLAN D103; T167 lost an answer under this profile). Nor is a model, an effort or the theme (`model`, `subagent_model`,
/// `effort`, `theme`): cost and taste stay the user's (PLAN.md D89). NOT
/// parity: haest does not read Claude Code's agents, commands, hooks,
/// permissions, user or plugin MCP servers, `@` imports, rules, memory or
/// output styles.
const CLAUDE: RawEntries = &[
    ("context", "agents,claude"),
    ("skills", "all"),
    ("skill_catalog", "true"),
    ("tools", "all"),
    ("agents", "true"),
    ("tool_guidance", "true"),
    ("monitor", "true"),
    ("loops", "true"),
    ("automations", "true"),
    ("web_search", "native"),
    ("clamp_max_tokens", "true"),
    ("mcp", "true"),
    ("workspace", "real"),
    // Claude Code hands its whole environment to what it starts.
    ("env_passthrough", "all"),
    // How Claude Code draws a turn at a terminal.
    ("ui", "tui"),
    // Claude Code caps no turn: no model calls, USD, wall clock or tokens
    // per turn, no size check before a request is sent, and no count of
    // turns nobody asked for (T147, caps-parity.md). 0 is no cap for each.
    // The conversation's budget (`max_conversation_usd`,
    // `max_conversation_tokens`) and the repeat guard stay at their
    // defaults, as Jonas chose.
    ("max_turn_steps", "0"),
    ("max_turn_usd", "0"),
    ("max_turn_minutes", "0"),
    ("max_turn_tokens", "0"),
    ("max_request_tokens", "0"),
    ("max_agent_turns", "0"),
    // Claude Code's subagent tree: 3 layers below main, 20 at once, and
    // no spend or wall clock of a subagent's own (its spend still counts
    // on the conversation's budget). `subagent_steps` keeps its default:
    // Claude Code's `maxTurns` default is undocumented.
    ("max_agent_depth", "3"),
    ("max_subagents", "20"),
    ("subagent_usd", "0"),
    ("subagent_minutes", "0"),
    ("subagent_isolation", "true"),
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
const FULL: RawEntries = &[
    ("anvil", "choice,gallery,input,scale"),
    ("thinking_display", "summarized"),
];

/// `freehand`: Bash, TaskStop for its background jobs, and a short prompt
/// that sets no workflow, after Freehand (arXiv 2612.02442), where frontier
/// models scored higher at lower cost with only a shell than inside their own
/// vendors' harnesses (and lower-tier models scored lower). TaskStop stops
/// the jobs Bash starts with `run_in_background` (T169: it comes with Bash's
/// word wherever the real disk gives Bash a job hub, as for any profile).
/// Every way to another tool shut, whatever the user's file says
/// (a profile wins over it): the other built-in tools, Monitor, loops, automations, Code,
/// agents, web search, image generation, the project's MCP servers, mods;
/// and no instruction files, skills, ANVIL or tool guidance. The real disk
/// and shell, as under `claude`, and a Bash call runs in the foreground up
/// to its timeout, as the paper's shell did: it never yields into a
/// background job (`timeouts.bash_yield`; the user's other timeouts stay, a
/// table merges key by key). The paper's history the model edits (`history_file`) and
/// its meter of tokens, cost and time after each step (`meter`). The user's
/// own choices still apply, since no profile sets them or they say what the
/// model may do: `mcp_config`'s servers, approvals, hooks,
/// `append_system_prompt`. And the paper's caps: none on a turn (the paper
/// runs to the model's own end), the conversation's budget and the repeat
/// guard at their defaults, as `claude`. Compaction at the window's 80% only
/// (`compact_at = 0`): the paper turns automatic compaction off and falls
/// back to one when the context overflows, and haest has no compaction
/// that waits for an overflow error, so this is its nearest form.
const FREEHAND: RawEntries = &[
    ("tools", "bash"),
    ("monitor", "false"),
    ("loops", "false"),
    ("automations", "false"),
    ("tool_guidance", "false"),
    ("code", "false"),
    ("agents", "false"),
    ("web_search", "off"),
    ("image", "false"),
    ("mcp", "false"),
    ("mods", "false"),
    ("project_mods", "false"),
    ("context", "none"),
    ("skills", "none"),
    ("anvil", "none"),
    ("workspace", "real"),
    ("timeouts", r#"{ bash_yield = "off" }"#),
    ("history_file", "true"),
    ("meter", "true"),
    ("max_turn_steps", "0"),
    ("max_turn_usd", "0"),
    ("max_turn_minutes", "0"),
    ("max_turn_tokens", "0"),
    ("max_request_tokens", "0"),
    ("compact_at", "0"),
    ("system_prompt", FREEHAND_IDENTITY),
];

/// The `freehand` profile's identity: the task is the model's, and so is the
/// way to it.
const FREEHAND_IDENTITY: &str = concat!(
    "You work on the user's task in a computer you reach through Bash: ",
    "it runs a shell command and returns what it printed. There is no required workflow. ",
    "You decide how to explore, what to read, when to write code, when to test and when ",
    "the task is done. Use any program the machine has, write scripts when they save you ",
    "steps, and run several commands in one call when that is quicker. Every call costs ",
    "tokens and time, so spend them where they help. When the task is done, end your turn ",
    "with the answer the user asked for.",
);

/// A profile haest ships.
pub(crate) struct Builtin {
    pub(crate) name: &'static str,
    /// Its entries, list after list: `full`'s are `claude`'s, then its own.
    parts: &'static [RawEntries],
}

impl Builtin {
    /// Every setting it sets, in order.
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&'static str, &'static str)> + use<> {
        self.parts.iter().copied().flatten().copied()
    }
}

/// Each profile haest ships.
pub(crate) const BUILTIN: &[Builtin] = &[
    Builtin {
        name: "claude",
        parts: &[CLAUDE],
    },
    Builtin {
        name: "full",
        parts: &[CLAUDE, FULL],
    },
    Builtin {
        name: "freehand",
        parts: &[FREEHAND],
    },
];

/// The profile `name`: the built-in one, then each layer's table of it on
/// top. Each value says which it came from ([`Source::BuiltinProfile`],
/// [`Source::Profile`]).
pub(crate) fn layer(name: &str, stack: &Stack) -> Result<Layer, ConfigError> {
    let builtin = BUILTIN.iter().find(|b| b.name == name);
    let tables = stack.profile_tables(name);
    if builtin.is_none() && tables.is_empty() {
        // Each once: a file's table may add to a built-in one, or to another file's.
        let mut known: Vec<String> = Vec::new();
        for n in BUILTIN.iter().map(|b| b.name).chain(stack.profile_names()) {
            if !known.iter().any(|k| k == n) {
                known.push(n.into());
            }
        }
        return Err(ConfigError::UnknownProfile {
            name: name.into(),
            known,
        });
    }
    let built_in = Source::BuiltinProfile(name.to_string());
    let given = builtin
        .into_iter()
        .flat_map(Builtin::entries)
        .map(|(key, raw)| Given::new(key, raw, built_in.clone()))
        .collect();
    let mut layer = Layer::checked(given)?;
    let source = Source::Profile(name.to_string());
    let tables = tables.into_iter().flatten();
    layer
        .values
        .extend(tables.map(|(def, value)| (*def, value.clone(), source.clone())));
    Ok(layer)
}
