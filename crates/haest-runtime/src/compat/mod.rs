//! `claude-code` compat: the interactive Claude Code request shape, from a
//! versioned snapshot, filtered to what this haest actually implements and
//! has enabled.
//!
//! The snapshot holds Claude Code's prompt and tool definitions. Nothing in
//! it is telemetry or per-install identity. Tools are adapted through
//! [`ToolOverride`](haest_core::ToolOverride): Claude's description and
//! schema over haest's implementation, with fields haest does not implement
//! removed rather than advertised as no-ops.

mod prompt;
mod shape;
mod tools;

use std::sync::LazyLock;

use haest_core::{
    Tools,
    catalog::ModelInfo,
    context::{PromptInputs, PromptSections},
    deferred_tools::{DeferMode, ToolDeferral},
    provider::{Effort, ProviderRequestShape},
    tool::{ToolSource, ToolSourceRef},
};
use haest_settings::CompatMode;
use serde::Deserialize;
use serde_json::Value;

use crate::refused::RefusedTools;

/// The Claude Code version the bundled snapshot was captured from.
pub(crate) const CLAUDE_CODE_VERSION: &str = "2.1.354.952";

/// The interactive identity, sent as its own system block by Claude Code.
pub(crate) const CLAUDE_CODE_IDENTITY: &str =
    "You are Claude Code, Anthropic's official CLI for Claude.";

#[derive(Debug, Deserialize)]
pub(super) struct ToolSnapshot {
    pub version: String,
    pub tools: Vec<ToolSpec>,
}

#[derive(Debug, Deserialize)]
pub(super) struct ToolSpec {
    pub name: String,
    pub availability: Availability,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Availability {
    Direct,
    Deferred,
}

static SNAPSHOT: LazyLock<ToolSnapshot> = LazyLock::new(|| {
    let snapshot: ToolSnapshot =
        serde_json::from_str(include_str!("snapshots/claude-code-2.1.354.952/tools.json"))
            .expect("the bundled Claude Code tool snapshot parses");
    assert_eq!(
        snapshot.version, CLAUDE_CODE_VERSION,
        "the bundled tool snapshot is the version this code targets"
    );
    snapshot
});

pub(super) fn snapshot() -> &'static ToolSnapshot {
    &SNAPSHOT
}

/// A model the snapshot has a prompt for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClaudeModel {
    Haiku55,
    Sonnet55,
    Sonnet56,
}

impl ClaudeModel {
    /// The snapshot's model for `info`: catalog family/tier/generation, never
    /// a provider-specific model id. None when the snapshot has no prompt for
    /// it, so compat falls back to haest's own rather than guessing.
    fn from_info(info: &ModelInfo) -> Option<Self> {
        if info.family.as_deref() != Some("anthropic") {
            return None;
        }
        let generation = (info.generation? * 10.0).round() as i64;
        match (info.tier.as_deref()?, generation) {
            ("haiku", 55) => Some(Self::Haiku55),
            ("sonnet", 55) => Some(Self::Sonnet55),
            ("sonnet", 56) => Some(Self::Sonnet56),
            _ => None,
        }
    }

    /// The prompt template, with markers for the sections haest fills.
    fn template(self) -> &'static str {
        match self {
            Self::Haiku55 => {
                include_str!("snapshots/claude-code-2.1.354.952/prompts/claude-haiku-5-5.txt")
            }
            Self::Sonnet55 => {
                include_str!("snapshots/claude-code-2.1.354.952/prompts/claude-sonnet-5-5.txt")
            }
            Self::Sonnet56 => {
                include_str!("snapshots/claude-code-2.1.354.952/prompts/claude-sonnet-5-6.txt")
            }
        }
    }
}

/// Compat for one conversation: the snapshot's tools and the model's prompt.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Compat {
    model: ClaudeModel,
}

impl Compat {
    /// Compat when `mode` asks for it and the snapshot has `model`'s prompt.
    /// `model` is the resolved model's catalog row. None means no compat:
    /// haest's own prompt and tools, not a half-guessed Claude shape.
    pub(crate) fn new(mode: CompatMode, model: Option<&ModelInfo>) -> Option<Self> {
        if mode != CompatMode::ClaudeCode {
            return None;
        }
        Some(Self {
            model: ClaudeModel::from_info(model?)?,
        })
    }

    /// The direct tools Claude Code keeps eager; every other compat tool
    /// defers behind ToolSearch when `deferred_tools = "grow"`.
    fn direct_names(self) -> impl Iterator<Item = &'static str> {
        SNAPSHOT
            .tools
            .iter()
            .filter(|t| t.availability == Availability::Direct)
            .map(|t| t.name.as_str())
    }

    /// The conversation's deferral: compat's direct/deferred split, not
    /// haest's MCP-only default, so Claude's deferred tools really do hide
    /// behind ToolSearch.
    pub(crate) fn deferral(self, mode: DeferMode) -> ToolDeferral {
        let deferral = ToolDeferral::new(mode);
        match mode {
            DeferMode::Grow => deferral.deferring_all_except(self.direct_names()),
            DeferMode::Off => deferral,
        }
    }

    /// The conversation's tools through compat and deferral: compat wraps the
    /// live source on both sides, so ToolSearch sees compat specs and the
    /// final list is Claude's direct tools, ToolSearch, then loaded deferred
    /// tools in Claude's order.
    pub(crate) fn deferred(
        self,
        refused: &RefusedTools,
        source: ToolSourceRef,
        deferral: ToolDeferral,
    ) -> ToolSourceRef {
        let source = self.wrap_source(source);
        let tools = refused.deferred(source, deferral);
        self.wrap_source(tools)
    }

    /// A live source through the compat filter, for both advertised and
    /// callable tools. Applied before deferral (so ToolSearch sees compat
    /// specs) and after it (so ToolSearch and loaded tools sit in Claude's
    /// order).
    pub(crate) fn wrap_source(self, source: ToolSourceRef) -> ToolSourceRef {
        ToolSourceRef::new(CompatSource { inner: source })
    }

    /// The compat system prompt for `model`, with haest's real dynamic
    /// sections and operational tail.
    pub(crate) fn prompt(
        self,
        inputs: &haest_core::context::PromptInputs,
        sections: &haest_core::context::PromptSections,
    ) -> String {
        prompt::render(self.model, inputs, sections)
    }

    /// The provider wire shape: the system blocks, the interactive beta and
    /// stainless headers, the body fields Claude Code adds, and the one-hour
    /// system cache.
    pub(crate) fn request_shape(
        self,
        inputs: &PromptInputs,
        sections: &PromptSections,
        effort: Option<Effort>,
        deferred_tools: &[String],
    ) -> ProviderRequestShape {
        shape::request_shape(self.model, inputs, sections, effort, deferred_tools)
    }
}

struct CompatSource {
    inner: ToolSourceRef,
}

impl ToolSource for CompatSource {
    fn tools(&self) -> Tools {
        let present = tools::present_names(&self.inner.callable());
        tools::apply_with_present(self.inner.tools(), present)
    }

    fn callable(&self) -> Tools {
        let all = self.inner.callable();
        let present = tools::present_names(&all);
        tools::apply_with_present(all, present)
    }
}

/// A compat tool, for tests and inspection.
#[cfg(test)]
pub(crate) fn tool_names() -> Vec<&'static str> {
    SNAPSHOT.tools.iter().map(|t| t.name.as_str()).collect()
}

#[cfg(test)]
mod tests;
