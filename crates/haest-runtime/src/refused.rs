//! The tools the human refused for the session (`/disable-tool`, D92):
//! [`RefusedTools`], the set every agent of the conversation reads at each
//! call, and [`Runtime::disable_tool`] / [`Runtime::enable_tool`].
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
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use haest_core::{
    ToolRef, Tools,
    error::report,
    now_ms,
    session::SessionRecord,
    tool::{JsonMap, ToolContext, ToolError, ToolOutput, ToolWrapper},
};

use crate::{Runtime, RuntimeHooks, Ui, UnknownTool};

/// The names of the refused tools. A cheap `Clone`: every clone is the one
/// set, which main's tools, every subagent's and every Code program's read
/// at each call, so a change reaches a subagent already running.
#[derive(Debug, Clone, Default)]
pub(crate) struct RefusedTools(Arc<Mutex<BTreeSet<String>>>);

impl RefusedTools {
    /// The refused names, sorted.
    pub(crate) fn names(&self) -> Vec<String> {
        self.0.lock().unwrap().iter().cloned().collect()
    }

    fn has(&self, name: &str) -> bool {
        self.0.lock().unwrap().contains(name)
    }

    /// Refuse exactly `names` from now on (a resumed session's set).
    pub(crate) fn restore(&self, names: impl IntoIterator<Item = String>) {
        *self.0.lock().unwrap() = names.into_iter().collect();
    }

    /// `name` refused (`on`) or not; whether that changed anything.
    fn set(&self, name: &str, on: bool) -> bool {
        let mut set = self.0.lock().unwrap();
        if on {
            set.insert(name.to_string())
        } else {
            set.remove(name)
        }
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
        "Refused: {name} is disabled for this session by the user. Do not call it again; find another way or ask the user."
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

impl<U> Runtime<U> {
    /// The tools refused for this session ([`disable_tool`](Self::disable_tool)),
    /// sorted by name.
    pub fn disabled_tools(&self) -> Vec<String> {
        self.refused.names()
    }

    /// Refuse `name` for the rest of the session, main's calls and every
    /// subagent's alike: the tool stays offered to the model (so its prompt
    /// cache holds), and each call of it is answered as refused before any
    /// mod or approval is asked. Saved with the session. Returns whether it
    /// was not refused before.
    ///
    /// # Errors
    ///
    /// [`UnknownTool`] when the conversation has no tool of that name.
    pub fn disable_tool(&self, name: &str) -> Result<bool, UnknownTool> {
        self.known(name)?;
        Ok(self.switch(name, true))
    }

    /// Take back a [`disable_tool`](Self::disable_tool): `name` is called as
    /// before from the next call on. Returns whether it was refused.
    ///
    /// # Errors
    ///
    /// [`UnknownTool`] when `name` is neither refused nor a tool of the
    /// conversation. A refused tool that has gone since (its MCP server
    /// left) is taken back all the same.
    pub fn enable_tool(&self, name: &str) -> Result<bool, UnknownTool> {
        if self.refused.has(name) {
            return Ok(self.switch(name, false));
        }
        self.known(name)?;
        Ok(false)
    }

    /// `name` refused (`on`) or not, recorded when that changed anything.
    fn switch(&self, name: &str, on: bool) -> bool {
        let changed = self.refused.set(name, on);
        if changed {
            self.refused.record(&self.hooks);
        }
        changed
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
        let off = rt.disabled_tools();
        let text = if off.is_empty() {
            "No tool is disabled for this session.".to_string()
        } else {
            format!("Disabled for this session: {}", off.join(", "))
        };
        return rt.hooks().info(&text);
    }
    match rt.disable_tool(name) {
        Ok(true) => rt.hooks().info(&format!(
            "{name} is disabled for this session: every call of it is refused. /enable-tool {name} takes it back."
        )),
        Ok(false) => rt.hooks().info(&format!("{name} was disabled already.")),
        Err(e) => not_a_tool(rt, &e),
    }
}

/// `/enable-tool <name>`: take a refusal back.
pub(crate) fn enable<U: Ui>(rt: &Runtime<U>, name: &str) {
    if name.is_empty() {
        return rt.hooks().error(
            "Usage: /enable-tool <name>. /disable-tool lists the tools disabled for this session.",
        );
    }
    match rt.enable_tool(name) {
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
