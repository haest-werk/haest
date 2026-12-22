//! What a host changes about the agent tools ([`AgentToolOptions`]), and its
//! kinds of subagent ([`SubagentTypes`]).

use haest_core::caps::SubagentCaps;

use super::{SCHEMA_RETRIES, SubagentBudget, budget::Reach};

/// A host's kinds of subagent, under the common `subagent_type` key: what
/// the model may pick, and what it reads about each. The default hub has the
/// ones its parent gives
/// ([`SubagentParent::agent_tool_options`](super::SubagentParent::agent_tool_options));
/// none unless it gives some.
///
/// The default kind is always one of the kinds, so building them cannot fail.
///
/// ```
/// use haest_tools::SubagentTypes;
///
/// let kinds = SubagentTypes::new("explore")
///     .with_kinds(["explore", "general"])
///     .with_description("explore only reads");
/// assert_eq!(kinds.default_kind(), "explore");
/// assert_eq!(kinds.names(), ["explore", "general"]);
/// // A default left out of the kinds is one of them, first.
/// assert_eq!(SubagentTypes::new("general").with_kinds(["explore"]).names(), ["general", "explore"]);
///
/// // A kind that only reads can skip the instruction files (AGENTS.md, CLAUDE.md).
/// let kinds = kinds.with_kinds_omitting_context(["explore"]);
/// assert!(kinds.omits_context("explore"));
/// assert!(!kinds.omits_context("general"));
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct SubagentTypes {
    names: Vec<String>,
    default: String,
    description: String,
    omitting_context: Vec<String>,
}

impl SubagentTypes {
    /// One kind, `default`: what an Agent call that names none gets. Add the
    /// others with [`with_kinds`](Self::with_kinds).
    pub fn new(default: impl Into<String>) -> Self {
        let default = default.into();
        Self {
            names: vec![default.clone()],
            default,
            description: String::new(),
            omitting_context: Vec::new(),
        }
    }

    /// The same, the model offered `kinds` (the parameter's `enum`), in this
    /// order; the default kind first when it is not among them.
    #[must_use]
    pub fn with_kinds(mut self, kinds: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let mut names: Vec<String> = Vec::new();
        for kind in kinds.into_iter().map(Into::into) {
            if !names.contains(&kind) {
                names.push(kind);
            }
        }
        if !names.contains(&self.default) {
            names.insert(0, self.default.clone());
        }
        self.names = names;
        self
    }

    /// The same, with the parameter's description: what each kind may do.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// The same, a subagent of one of `kinds` started without its system
    /// prompt's instruction files (`AGENTS.md`, `CLAUDE.md`, whatever the
    /// `context` setting names) unless its call says otherwise
    /// ([`SpawnInput::with_omit_context`](super::SpawnInput::with_omit_context)),
    /// as Claude Code's Explore agent runs without `CLAUDE.md`. For a kind
    /// whose task is self-contained and read-only; never one that edits
    /// files, builds, runs tests or commits. A name that is not one of the
    /// kinds does nothing.
    #[must_use]
    pub fn with_kinds_omitting_context(
        mut self,
        kinds: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.omitting_context = kinds.into_iter().map(Into::into).collect();
        self
    }

    /// The kinds the model may name. An Agent call that names another is an
    /// input error.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// What an Agent call that names no kind gets; one of [`names`](Self::names).
    pub fn default_kind(&self) -> &str {
        &self.default
    }

    /// The parameter's description: what each kind may do.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// Whether a subagent of `kind` starts without the instruction files
    /// when its call says nothing of it
    /// ([`with_kinds_omitting_context`](Self::with_kinds_omitting_context)).
    pub fn omits_context(&self, kind: &str) -> bool {
        self.omitting_context.iter().any(|k| k == kind)
    }
}

/// PLUG POINT: what a host changes about the agent tools
/// ([`agent_tools`](super::agent_tools)).
///
/// The default: the Agent tool, haest's own `model` text, no kinds, no
/// budgets. The `with_*` setters change each.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one field per on/off option of the Agent tool, each independent"
)]
pub struct AgentToolOptions {
    /// The Agent tool is there.
    pub(super) can_spawn: bool,
    /// Adds the `subagent_type` parameter.
    pub(super) types: Option<SubagentTypes>,
    /// None = haest's own.
    pub(super) model_description: Option<String>,
    /// None = no `budget` parameter.
    pub(super) budget_caps: Option<SubagentBudget>,
    /// How far a `budget` may go: within `budget_caps`, or above them.
    pub(super) budget_reach: Reach,
    /// SendMessage reopens a subagent that ended.
    pub(super) reopen: bool,
    /// None = a program's Agent line names no number.
    pub(super) max_concurrent: Option<usize>,
    /// What stops each subagent, said in the Agent tool's description; None
    /// (a host's own directory) says nothing.
    pub(super) caps: Option<SubagentCaps>,
    /// The Agent tool's description teaches when and how to delegate.
    pub(super) guidance: bool,
    /// How many times a typed answer that does not match is asked again.
    pub(super) schema_retries: usize,
    /// Adds the `omit_context` parameter.
    pub(super) omit_context: bool,
    /// Adds the `isolation` parameter.
    pub(super) isolation: bool,
}

impl Default for AgentToolOptions {
    fn default() -> Self {
        Self {
            can_spawn: true,
            types: None,
            model_description: None,
            budget_caps: None,
            budget_reach: Reach::Within,
            reopen: false,
            max_concurrent: None,
            caps: None,
            guidance: false,
            schema_retries: SCHEMA_RETRIES,
            omit_context: false,
            isolation: false,
        }
    }
}

impl AgentToolOptions {
    /// Whether the caller may still start subagents: the Agent tool is there.
    /// False at the depth cap (SendMessage and StopAgent stay). True by
    /// default; [`SubagentHub::tools_for`](super::SubagentHub::tools_for)
    /// sets it from its caps.
    #[must_use]
    pub fn with_can_spawn(mut self, can_spawn: bool) -> Self {
        self.can_spawn = can_spawn;
        self
    }

    /// The host's kinds of subagent: adds the `subagent_type` parameter.
    #[must_use]
    pub fn with_types(mut self, types: SubagentTypes) -> Self {
        self.types = Some(types);
        self
    }

    /// The `model` parameter's description, e.g. the models this host
    /// offers, in place of haest's own ("provider:model to run it on ...").
    #[must_use]
    pub fn with_model_description(mut self, description: impl Into<String>) -> Self {
        self.model_description = Some(description.into());
        self
    }

    /// The Agent tool takes a `budget {usd, minutes}`, each value clamped to
    /// `caps` (it only tightens; an absent one is the cap) unless
    /// [`with_budget_above_caps`](Self::with_budget_above_caps), and the
    /// time must fit what is left of the caller's turn. Without it there is no such
    /// parameter (Claude Code's schema).
    /// [`SubagentHub::tools_for`](super::SubagentHub::tools_for) sets it
    /// from its caps when
    /// [`SubagentCaps::budgets`](haest_core::caps::SubagentCaps::budgets) is
    /// on, and clears it when off.
    #[must_use]
    pub fn with_budget_caps(mut self, caps: SubagentBudget) -> Self {
        self.budget_caps = Some(caps);
        self
    }

    /// With [`with_budget_caps`](Self::with_budget_caps), a `budget` value
    /// may also go above the caps (`true`): they are only what an absent
    /// value is, and the time still has to fit what is left of the caller's
    /// turn. Off by default.
    /// [`SubagentHub::tools_for`](super::SubagentHub::tools_for) turns it on
    /// for main under
    /// [`SubagentBudgets::Main`](haest_core::caps::SubagentBudgets::Main).
    #[must_use]
    pub fn with_budget_above_caps(mut self, above: bool) -> Self {
        self.budget_reach = if above { Reach::Above } else { Reach::Within };
        self
    }

    /// SendMessage reopens a subagent that ended, however it ended
    /// (`true`): its description says so, and, with
    /// [`with_budget_caps`](Self::with_budget_caps), it takes the Agent
    /// tool's `budget` for the new turn. Off by default, and SendMessage
    /// reads as it always did.
    /// [`SubagentHub::tools_for`](super::SubagentHub::tools_for) turns it on
    /// for main when
    /// [`SubagentCaps::resumes`](haest_core::caps::SubagentCaps::resumes) is
    /// above 0 (the `subagent_resumes` setting).
    #[must_use]
    pub fn with_reopen(mut self, reopen: bool) -> Self {
        self.reopen = reopen;
        self
    }

    /// How many subagents run at once at most, across the whole tree: a
    /// Code program's Agent line says it, so a fan-out knows its batch.
    /// The model's own Agent reads as before. Without it the line names no
    /// number; [`SubagentHub::tools_for`](super::SubagentHub::tools_for)
    /// sets it from
    /// [`SubagentCaps::max_concurrent`](haest_core::caps::SubagentCaps::max_concurrent).
    #[must_use]
    pub fn with_max_concurrent(mut self, max: usize) -> Self {
        self.max_concurrent = Some(max);
        self
    }

    /// How many times a typed answer (a program's Agent `schema`) that does
    /// not match is told why and asked again, in the same turn: each try is
    /// one more model call. [`SCHEMA_RETRIES`] (2) by default; the
    /// [`SubagentHub`](super::SubagentHub) reads it from its parent's
    /// [`agent_tool_options`](super::SubagentParent::agent_tool_options).
    #[must_use]
    pub fn with_schema_retries(mut self, retries: usize) -> Self {
        self.schema_retries = retries;
        self
    }

    /// Whether the Agent tool's description teaches delegating (`true`): when
    /// to start a subagent and when to do the work yourself, how to brief
    /// one, that it is how a subagent on another model runs (never another
    /// agent program through Bash), not to poll one in the background, and
    /// what stops each. Off by default, which keeps haest 0.8.0's text; the
    /// [`SubagentHub`](super::SubagentHub) reads it from its parent's
    /// [`agent_tool_options`](super::SubagentParent::agent_tool_options).
    #[must_use]
    pub fn with_guidance(mut self, on: bool) -> Self {
        self.guidance = on;
        self
    }

    /// The Agent tool takes `omit_context` (`true`): a call that sets it
    /// starts a subagent whose system prompt leaves out the instruction
    /// files (`AGENTS.md`, `CLAUDE.md`), for a self-contained, read-only task
    /// whose brief carries everything it needs ([`SpawnInput::omit_context`](super::SpawnInput::omit_context)).
    /// Off by default, and the Agent tool's parameters are Claude Code's.
    /// [`SubagentHub::tools_for`](super::SubagentHub::tools_for) sets it from
    /// [`SubagentCaps::omit_context`](haest_core::caps::SubagentCaps::omit_context)
    /// (the `subagent_omit_context` setting).
    #[must_use]
    pub fn with_omit_context(mut self, on: bool) -> Self {
        self.omit_context = on;
        self
    }

    /// The Agent tool takes `isolation` (`true`): `"worktree"` runs the
    /// subagent in a git worktree of its own, which the host makes
    /// ([`SpawnInput::isolation`](super::SpawnInput::isolation)). Off by
    /// default, and a call that asks for one is refused.
    /// [`SubagentHub::tools_for`](super::SubagentHub::tools_for) sets it from
    /// [`SubagentCaps::isolation`](haest_core::caps::SubagentCaps::isolation)
    /// (the `subagent_isolation` setting).
    #[must_use]
    pub fn with_isolation(mut self, on: bool) -> Self {
        self.isolation = on;
        self
    }

    /// SendMessage reopens and takes a `budget` for it: the caps it is fitted
    /// to, when both are on.
    pub(super) fn reopen_budget_caps(&self) -> Option<&SubagentBudget> {
        self.budget_caps.as_ref().filter(|_| self.reopen)
    }
}
