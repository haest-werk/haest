//! What the conversation's own frames that may grow carry: [`Compacted`]
//! and [`SubagentStarted`].

use serde::{Deserialize, Serialize};

use super::CompactTrigger;
use crate::words::lenient;

/// The conversation was compacted: what an
/// [`Outbound::Compacted`](crate::Outbound::Compacted) frame carries. Made
/// with [`Compacted::new`]; it may gain fields, so a pattern ends in `..`.
///
/// ```
/// use haest_wire::{CompactTrigger, Compacted, Outbound};
///
/// let cut = Compacted::new(CompactTrigger::Manual, 4, "Earlier: x.")
///     .with_context_before(90_000)
///     .with_context_after(12_000);
/// let line = serde_json::to_string(&Outbound::Compacted(cut))?;
/// assert_eq!(
///     line,
///     r#"{"type":"compacted","trigger":"manual","kept":4,"summary":"Earlier: x.","contextBefore":90000,"contextAfter":12000}"#
/// );
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Compacted {
    /// Who asked for it.
    #[serde(deserialize_with = "lenient")]
    pub trigger: CompactTrigger,
    /// Messages kept verbatim after the summary.
    pub kept: u64,
    /// The summary that now stands in for everything before them.
    pub summary: String,
    /// The last model call's context tokens before the cut; None when no
    /// call had measured it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_before: Option<u64>,
    /// About how many tokens the next model call sends (system prompt,
    /// tools, summary, kept messages), estimated and scaled by how the last
    /// measured call compared with its own estimate: no call has measured
    /// the new context yet. A context meter reads it until the next
    /// `status` measures one. None when haest could not estimate it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_after: Option<u64>,
}

impl Compacted {
    /// The conversation was compacted, as `trigger` asked: `summary` now
    /// stands in for everything before the last `kept` messages. The context
    /// before and after is unknown until
    /// [`with_context_before`](Self::with_context_before) and
    /// [`with_context_after`](Self::with_context_after) give it.
    pub fn new(trigger: CompactTrigger, kept: u64, summary: impl Into<String>) -> Self {
        Self {
            trigger,
            kept,
            summary: summary.into(),
            context_before: None,
            context_after: None,
        }
    }

    /// The same, the context `tokens` before the cut.
    #[must_use]
    pub fn with_context_before(mut self, tokens: u64) -> Self {
        self.context_before = Some(tokens);
        self
    }

    /// The same, the context about `tokens` after it.
    #[must_use]
    pub fn with_context_after(mut self, tokens: u64) -> Self {
        self.context_after = Some(tokens);
        self
    }
}

/// A subagent's turn is about to run: what an
/// [`Outbound::SubagentStarted`](crate::Outbound::SubagentStarted) frame
/// carries. Made with [`SubagentStarted::new`]; it may gain fields, so a
/// pattern ends in `..`.
///
/// ```
/// use haest_wire::{Outbound, SubagentStarted};
///
/// let started = SubagentStarted::new("reader", "main", "read the docs");
/// let line = serde_json::to_string(&Outbound::SubagentStarted(started))?;
/// assert_eq!(
///     line,
///     r#"{"type":"subagent_started","name":"reader","parent":"main","description":"read the docs"}"#
/// );
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SubagentStarted {
    /// Its address, as the agent tools name it (unique while it runs).
    pub name: String,
    /// The agent that started it.
    pub parent: String,
    /// What it was asked to do, in short.
    pub description: String,
}

impl SubagentStarted {
    /// Subagent `name`, started by `parent` to do what `description` says
    /// in short.
    pub fn new(
        name: impl Into<String>,
        parent: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            parent: parent.into(),
            description: description.into(),
        }
    }
}
