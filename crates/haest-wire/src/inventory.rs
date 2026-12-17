//! [`Inventory`]: what a conversation has to offer, as the `inventory`
//! request's reply carries it.

use serde::{Deserialize, Serialize};

use crate::{
    status::is_false,
    words::{lenient, word_enum},
};

/// What a conversation has to offer a peer that shows it: the reply to an
/// `inventory` request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Inventory {
    /// haest's version.
    pub version: String,
    /// The tools the model is offered now, by name, in the order it sees
    /// them. A deferred tool not yet loaded is not among them.
    pub tools: Vec<String>,
    /// The slash commands a turn's text may start with, without the `/`:
    /// haest's own, then the mods'. A skill is one too ([`skills`](Self::skills)).
    pub commands: Vec<String>,
    /// The skills found, by name; `/<name>` runs one.
    pub skills: Vec<String>,
    /// The subagent kinds the Agent tool may name; empty when it names none.
    pub agents: Vec<String>,
    /// The MCP servers it was set up with: each connected one in the order it
    /// was added, then each that failed.
    pub mcp_servers: Vec<McpServerInfo>,
    /// The ANVIL block kinds its human is asked with (the `anvil`
    /// setting), by name as `--anvil` spells them; empty when none, and
    /// from a haest older than this field. A peer that shows the
    /// conversation tells by it which blocks in an answer ask something.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anvil: Vec<String>,
    /// The model aliases `/model` takes, haest's and the user's, by name,
    /// each with the spec it runs on now where that is known
    /// ([`AliasInfo::spec`]); empty when none, and from a haest older than
    /// this field. A peer that shows the conversation offers them in its
    /// model picker.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<AliasInfo>,
}

impl Inventory {
    /// An empty inventory of haest `version`.
    pub fn new(version: impl Into<String>) -> Self {
        Self {
            version: version.into(),
            ..Self::default()
        }
    }
}

word_enum! {
    /// Where an MCP server stands ([`McpServerInfo`]). More may come: a
    /// `match` has a `_` arm. In a reply, a word this haest does not know
    /// reads as `failed`: its tools are never taken as offered.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum McpState ("MCP server state", unknown = Failed) {
        /// Connected: its tools are offered.
        Connected = "connected",
        /// It did not connect; its tools are not offered.
        Failed = "failed",
    }
}

/// One MCP server, as [`Inventory::mcp_servers`] lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct McpServerInfo {
    /// Its name in the settings.
    pub name: String,
    /// Whether it connected.
    #[serde(deserialize_with = "lenient")]
    pub status: McpState,
    /// Why it failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl McpServerInfo {
    /// The server `name`, connected.
    pub fn connected(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: McpState::Connected,
            error: None,
        }
    }

    /// The server `name`, failed for `error`.
    pub fn failed(name: impl Into<String>, error: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: McpState::Failed,
            error: Some(error.into()),
        }
    }
}

/// One model alias, as [`Inventory::aliases`] lists it.
///
/// ```
/// use haest_wire::AliasInfo;
///
/// let mine = AliasInfo::new("mine", Some("opencode-go:glm-5.4".into())).with_user(true);
/// assert_eq!(mine.spec.as_deref(), Some("opencode-go:glm-5.4"));
/// assert!(mine.user);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AliasInfo {
    /// The alias (`opus`, `ember`, one of the user's), as `/model` takes it.
    pub name: String,
    /// The `provider:model` spec `/model <name>` would switch to at the
    /// moment of the reply. It is told without building a provider or
    /// asking for a key, from what the conversation found when it last
    /// tried each provider: its start tries main's, and every alias's when
    /// subagents are on (the Agent tool lists the aliases a subagent can
    /// run on); a model call, a `/model` and a subagent's start try theirs.
    /// `/model` tries the alias's specs best first (the provider main is on
    /// first) and passes over a provider that is not here or has no key.
    /// None (absent) when that walk:
    ///
    /// - reaches a provider the conversation has not tried yet, or whose
    ///   last try failed for a reason other than a missing key (a key
    ///   command that failed): only trying it, which may run that command,
    ///   tells; or
    /// - passes over every spec: nothing here serves it now.
    ///
    /// No frame announces a change: a peer asks for the inventory again
    /// after anything that may move it (a `/model`, an `/alias`, a turn).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    /// The user set it (`/alias`, the `model_aliases` setting); false for
    /// one of haest's own. Absent while false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub user: bool,
}

impl AliasInfo {
    /// haest's alias `name`, running on `spec` now (None: not known to run
    /// on anything; [`spec`](Self::spec) says when).
    pub fn new(name: impl Into<String>, spec: Option<String>) -> Self {
        Self {
            name: name.into(),
            spec,
            user: false,
        }
    }

    /// Marks it as the user's own (true) or haest's (false).
    #[must_use]
    pub fn with_user(mut self, user: bool) -> Self {
        self.user = user;
        self
    }
}
