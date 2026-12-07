//! The tools the human refused for the conversation (`/disable-tool`, D92):
//! [`RefusedTools`], the set every agent of the conversation reads at each
//! call, and [`Runtime::set_tool_refused`].
//!
//! A refused tool stays in the list the model is offered, byte for byte, so
//! the provider's prompt cache (whose prefix holds the tool list) is kept;
//! every call of it is answered as refused before it reaches the mods'
//! hooks, so neither a mod nor the approval gate is asked and the tool
//! never runs. Hiding a tool is the mods' own promise
//! ([`Mod::disabled_tools`](haest_mods::Mod::disabled_tools)): gone from the
//! list, one cache miss. The two are kept apart: a refused tool a mod also
//! hides is hidden.

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use async_trait::async_trait;
use haest_core::{
    ToolRef, ToolSourceRef, Tools,
    deferred_tools::ToolDeferral,
    error::report,
    now_ms,
    session::SessionRecord,
    tool::{JsonMap, ToolContext, ToolError, ToolOutput, ToolSource, ToolWrapper},
};
use haest_tools::DeferredTools;

use crate::{Runtime, RuntimeHooks, Ui, UnknownTool};

/// The names of the refused tools. A cheap `Clone`: every clone is the one
/// set, which main's tools, every subagent's and every Code program's read
/// at each call, so a change reaches a subagent already running.
#[derive(Debug, Clone, Default)]
pub(crate) struct RefusedTools(Arc<Mutex<BTreeSet<String>>>);

impl RefusedTools {
    /// The set. A panic while another held it left a whole set (each
    /// change is one insert, remove or swap), so a poisoned lock is taken.
    fn lock(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The refused names, sorted.
    pub(crate) fn names(&self) -> Vec<String> {
        self.lock().iter().cloned().collect()
    }

    fn has(&self, name: &str) -> bool {
        self.lock().contains(name)
    }

    /// Refuse exactly `names` from now on (a resumed session's set).
    pub(crate) fn restore(&self, names: impl IntoIterator<Item = String>) {
        *self.lock() = names.into_iter().collect();
    }

    /// `name` refused (`on`) or not; whether that changed anything.
    fn set(&self, name: &str, on: bool) -> bool {
        let mut set = self.lock();
        if on {
            set.insert(name.to_string())
        } else {
            set.remove(name)
        }
    }

    /// An agent's `source` behind `deferral`, guarded twice: inside, so a
    /// deferred tool CallTool runs (its by-name table holds the inner list)
    /// is refused; and outside, so are ToolSearch and CallTool, which the
    /// deferral adds, and a deferred tool called by name is refused before
    /// the deferral loads it into the list. The one place that rule lives:
    /// main's and every subagent's list is built here.
    pub(crate) fn deferred(
        &self,
        source: impl Into<ToolSourceRef>,
        deferral: ToolDeferral,
    ) -> ToolSourceRef {
        self.source(DeferredTools::new(self.source(source), deferral))
    }

    /// `source`'s tools as [`guard`](Self::guard) leaves them, at each call.
    pub(crate) fn source(&self, source: impl Into<ToolSourceRef>) -> ToolSourceRef {
        ToolSourceRef::new(Refusing {
            source: source.into(),
            refused: self.clone(),
        })
    }

    /// Each of `tools` as it is, but a call of it answered as refused while
    /// its name is in the set.
    pub(crate) fn guard(&self, tools: impl IntoIterator<Item = ToolRef>) -> Tools {
        tools
            .into_iter()
            .map(|tool| {
                ToolRef::new(Guarded {
                    tool,
                    refused: self.clone(),
                })
            })
            .collect()
    }

    /// The set as the session file keeps it: the whole set, the last wins.
    pub(crate) fn record(&self, hooks: &RuntimeHooks) {
        hooks.append(&SessionRecord::RefusedTools {
            t: now_ms(),
            tools: self.names(),
        });
    }
}

/// What the model reads for a call of a refused tool.
fn refusal(name: &str) -> ToolError {
    ToolError::Input(format!(
        "Refused: {name} is disabled for this conversation by the user. Do not call it again; find another way or ask the user."
    ))
}

/// One tool, refused while its name is in the set; everything else is the
/// tool's own, so the list the model is offered does not change.
struct Guarded {
    tool: ToolRef,
    refused: RefusedTools,
}

#[async_trait]
impl ToolWrapper for Guarded {
    fn inner(&self) -> &ToolRef {
        &self.tool
    }

    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        if self.refused.has(self.tool.name()) {
            return Err(refusal(self.tool.name()));
        }
        self.tool.execute(input, ctx).await
    }
}

/// A [`ToolSource`] whose every tool is [guarded](RefusedTools::guard).
struct Refusing {
    source: ToolSourceRef,
    refused: RefusedTools,
}

#[warn(clippy::missing_trait_methods)]
impl ToolSource for Refusing {
    fn tools(&self) -> Tools {
        self.refused.guard(self.source.tools())
    }
    fn callable(&self) -> Tools {
        self.refused.guard(self.source.callable())
    }
}

impl<U> Runtime<U> {
    /// The tools refused for the conversation
    /// ([`set_tool_refused`](Self::set_tool_refused)), sorted by name.
    pub fn refused_tools(&self) -> Vec<String> {
        self.refused.names()
    }

    /// Refuse `name` (`refused`) or take a refusal back (`!refused`), from
    /// the next call on. A refused tool stays offered to the model (so its
    /// prompt cache holds), and each call of it, main's, a subagent's or a
    /// Code program's, is answered as refused before any mod or approval is
    /// asked. The set is the conversation's: saved with the session, kept
    /// by a [`clear`](Self::clear). Returns whether it changed anything.
    ///
    /// Not [`Mod::disabled_tools`](haest_mods::Mod::disabled_tools), which
    /// hides a tool: gone from the list the model is offered.
    ///
    /// # Errors
    ///
    /// [`UnknownTool`] when the conversation has no tool `name`. Taking
    /// back the refusal of a tool that has gone since (its MCP server left)
    /// is no error.
    pub fn set_tool_refused(&self, name: &str, refused: bool) -> Result<bool, UnknownTool> {
        if refused || !self.refused.has(name) {
            self.known(name)?;
        }
        let changed = self.refused.set(name, refused);
        if changed {
            self.refused.record(&self.hooks);
        }
        Ok(changed)
    }

    /// Ok when the conversation offers a tool `name` (a deferred one too).
    fn known(&self, name: &str) -> Result<(), UnknownTool> {
        let tools = self.agent.deps().tools().callable();
        if tools.contains(name) {
            return Ok(());
        }
        Err(UnknownTool {
            name: name.to_string(),
            known: tools.iter().map(|t| t.name().to_string()).collect(),
        })
    }
}

/// `/disable-tool [name]`: refuse `name`; with no name, list what is refused.
pub(crate) fn disable<U: Ui>(rt: &Runtime<U>, name: &str) {
    if name.is_empty() {
        let off = rt.refused_tools();
        let text = if off.is_empty() {
            "No tool is disabled in this conversation.".to_string()
        } else {
            format!("Disabled in this conversation: {}", off.join(", "))
        };
        return rt.hooks().info(&text);
    }
    match rt.set_tool_refused(name, true) {
        Ok(true) => rt.hooks().info(&format!(
            "{name} is disabled: every call of it is refused, also after /clear and on resume. /enable-tool {name} takes it back."
        )),
        Ok(false) => rt.hooks().info(&format!("{name} was disabled already.")),
        Err(e) => not_a_tool(rt, &e),
    }
}

/// `/enable-tool <name>`: take a refusal back.
pub(crate) fn enable<U: Ui>(rt: &Runtime<U>, name: &str) {
    if name.is_empty() {
        return rt.hooks().error(
            "Usage: /enable-tool <name>. /disable-tool lists the tools disabled in this conversation.",
        );
    }
    match rt.set_tool_refused(name, false) {
        Ok(true) => rt.hooks().info(&format!("{name} is enabled again.")),
        Ok(false) => rt.hooks().info(&format!("{name} was not disabled.")),
        Err(e) => not_a_tool(rt, &e),
    }
}

/// A name that is no tool here; asking (ANVIL) is the usual mix-up, since
/// it is taught in the system prompt and is no tool to refuse.
fn not_a_tool<U: Ui>(rt: &Runtime<U>, e: &UnknownTool) {
    let mut text = format!("Nothing changed: {}.", report(e));
    if matches!(e.name.as_str(), "ask" | "anvil") {
        text.push_str(
            " Asking is ANVIL, taught in the system prompt, not a tool: turn the `anvil` setting off to stop it.",
        );
    }
    rt.hooks().error(&text);
}
