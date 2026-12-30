//! PLAN MODE (built-in mod): `/plan [what to plan]` -- or a host's plan toggle,
//! which runs the same command -- puts haest in read-only planning until
//! `/plan off`. Two halves, because instructions alone are only a request:
//!   - the system prompt gains the planning brief (what a plan skill would say);
//!   - every tool that is not read-only is refused, except the planning tools
//!     themselves (by default the task list, subagents, ToolSearch). Subagents
//!     run through the same mods, so they are read-only too.

mod exit;
#[cfg(test)]
mod tests;

use std::{fmt, sync::Arc};

use async_trait::async_trait;
use haest_core::{Tools, error::BoxError, tool::ToolContext};

pub use self::exit::EXIT_PLAN_TOOL;
use self::exit::{ExitPlan, Switch};
use crate::{
    CommandHelp,
    api::{Before, Mod, ModToolCall},
    env::ModEnv,
};

/// The slash command that drives plan mode, without its `/`: `/plan [topic]`
/// turns it on, `/plan off` turns it off.
pub const PLAN_COMMAND: &str = "plan";

/// The tools plan mode lets run though they are not read-only, unless a host
/// names others ([`PlanMod::with_planning_tools`]): haest's task list,
/// subagents and `ToolSearch`.
pub const PLANNING_TOOLS: &[&str] = &[
    "TaskCreate",
    "TaskUpdate",
    "TaskList",
    "TaskGet",
    "Agent",
    "SendMessage",
    "TaskStop",
    "ToolSearch",
];

/// The planning brief plan mode appends to the system prompt while it is on:
/// explore read-only, answer with a plan, record the steps as tasks, change
/// nothing.
pub const PLAN_PROMPT: &str = "# Plan mode is ON\nThe human wants a plan before any change. Explore with read-only tools (Read, Grep, Glob, WebFetch, subagents), then answer with the plan: the goal in a sentence, the files you would touch and why, the steps in order, the risks, and how you would verify it works. Record the steps with TaskCreate when you have it. Do NOT edit files or run commands -- those tools are refused until plan mode is off. When the plan is complete, hand it to ExitPlanMode: the human reads it, and an approved plan turns plan mode off.";

/// PLAN MODE (built in): read-only planning until the human turns it off,
/// or approves a plan the model hands to [`EXIT_PLAN_TOOL`]. A clone shares
/// the switch: a host keeps one to read [`is_on`](Self::is_on).
///
/// `/plan [what to plan]` -- or a host's plan toggle, which runs the same
/// command through [`Mods::command`](crate::Mods::command) -- turns it on;
/// `/plan off` turns it off. A topic after `/plan` goes to the model as
/// `Plan this (plan mode is on): <topic>`; a bare `/plan` sends nothing. Both
/// switches tell the human with a notice.
///
/// Two halves, because instructions alone are only a request:
/// - the system prompt gains the planning brief, [`PLAN_PROMPT`];
/// - every tool that is not read-only is refused, except the planning tools
///   themselves ([`PLANNING_TOOLS`] unless the host names others with
///   [`with_planning_tools`](Self::with_planning_tools)). Subagents run
///   through the same mods, so they are read-only too.
///
/// [`load_mods`](crate::load_mods) always adds it, off.
///
/// # Examples
///
/// ```
/// use haest_core::{ShutWorkspace, ToolContext, Tools, tool::input, workspace::WorkspaceMode};
/// use haest_mods::{CommandOutcome, ModOptions, ModTools, PLAN_PROMPT, load_mods};
/// use serde_json::json;
/// # use haest_mods::{ApprovalDecision, ApprovalRequest, ModUi};
/// # struct Terminal;
/// # #[async_trait::async_trait]
/// # impl ModUi for Terminal {
/// #     async fn ask(&self, _: ApprovalRequest, _: &tokio_util::sync::CancellationToken) -> ApprovalDecision { ApprovalDecision::Deny }
/// #     fn info(&self, text: &str) { println!("{text}") }
/// # }
/// # struct Write;
/// # #[async_trait::async_trait]
/// # impl haest_core::Tool for Write {
/// #     fn name(&self) -> &str { "Write" }
/// #     fn description(&self) -> String { "Write a file".into() }
/// #     fn parameters(&self) -> serde_json::Value { json!({"type": "object"}) }
/// #     fn kind(&self) -> &str { "file.write" }
/// #     async fn execute(&self, _: haest_core::tool::JsonMap, _: &ToolContext)
/// #         -> Result<haest_core::ToolOutput, haest_core::ToolError> {
/// #         Ok(haest_core::ToolOutput::text("written"))
/// #     }
/// # }
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_core::error::BoxError> {
/// let mods = load_mods(ModOptions::new("/project", WorkspaceMode::Sandbox), Terminal);
/// let tools = ModTools::wrap(&mods, Tools::new().with(Write));
/// let ctx = ToolContext::new("/project", ShutWorkspace);
/// let write = json!({ "file_path": "notes.md" });
///
/// // `/plan the migration`: plan mode on, and the topic goes to the model.
/// let sent = mods.command("/plan", "the migration").await;
/// assert!(matches!(sent, CommandOutcome::Prompt(text) if text.contains("the migration")));
/// assert!(mods.system_append().await.contains(PLAN_PROMPT));
/// assert!(tools[0].execute(input(write.clone())?, &ctx).await.is_err());
///
/// assert_eq!(mods.command("/plan", "off").await, CommandOutcome::Handled);
/// tools[0].execute(input(write)?, &ctx).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct PlanMod {
    switch: Arc<Switch>,
    planning_tools: Vec<String>,
}

impl fmt::Debug for PlanMod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlanMod")
            .field("on", &self.is_on())
            .field("listener", &self.switch.has_listener())
            .field("planning_tools", &self.planning_tools)
            .finish()
    }
}

impl Default for PlanMod {
    fn default() -> Self {
        Self::new()
    }
}

impl PlanMod {
    /// Plan mode, off, with the [`PLANNING_TOOLS`] and no listener.
    pub fn new() -> Self {
        Self {
            switch: Arc::default(),
            planning_tools: PLANNING_TOOLS.iter().map(|t| t.to_string()).collect(),
        }
    }

    /// Plan mode that tells `f` whenever it turns on (`true`) or off
    /// (`false`), however it was switched, so a host's plan toggle shows
    /// haest's state. `f` is called on the task that ran the command; keep it
    /// short.
    #[must_use]
    pub fn with_listener(self, f: impl Fn(bool) + Send + Sync + 'static) -> Self {
        self.switch.listen(Arc::new(f));
        self
    }

    /// Plan mode with these planning tools in place of [`PLANNING_TOOLS`]:
    /// the tools, by name, that run while it is on though they are not
    /// read-only (a host's own task list, say).
    #[must_use]
    pub fn with_planning_tools(
        mut self,
        names: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.planning_tools = names.into_iter().map(Into::into).collect();
        self
    }

    /// Whether plan mode is on right now.
    pub fn is_on(&self) -> bool {
        self.switch.is_on()
    }
}

#[async_trait]
impl Mod for PlanMod {
    fn name(&self) -> &str {
        "plan"
    }

    fn commands(&self) -> Vec<String> {
        vec![PLAN_COMMAND.into()]
    }

    fn command_help(&self, name: &str) -> Option<CommandHelp> {
        (name == PLAN_COMMAND).then(|| {
            CommandHelp::new(
                "Plan mode: haest reads and plans, and changes nothing until /plan off",
            )
            .with_args("[what to plan] | off")
        })
    }

    /// [`EXIT_PLAN_TOOL`] while plan mode is on, nothing else ever, and to
    /// the conversation's own agent alone: a subagent's plan is its
    /// parent's to use, never one that turns the conversation's plan mode
    /// off.
    fn main_tools(&self) -> Tools {
        if !self.is_on() {
            return Tools::new();
        }
        Tools::new().with(ExitPlan(self.switch.clone()))
    }

    async fn command(
        &self,
        _name: &str,
        args: &str,
        haest: &ModEnv,
    ) -> Result<Option<String>, BoxError> {
        let args = args.trim();
        let on = args != "off";
        self.switch.set(on);
        haest.info(if on {
            "Plan mode ON: read-only until /plan off."
        } else {
            "Plan mode off: every tool runs again."
        });
        Ok((on && !args.is_empty()).then(|| format!("Plan this (plan mode is on): {args}")))
    }

    async fn system_prompt(&self, _haest: &ModEnv) -> Result<Option<String>, BoxError> {
        Ok(self.is_on().then(|| PLAN_PROMPT.to_string()))
    }

    async fn tool_before(
        &self,
        call: &ModToolCall,
        ctx: &ToolContext,
        haest: &ModEnv,
    ) -> Result<Before, BoxError> {
        if call.name == EXIT_PLAN_TOOL {
            return Ok(exit::approve(&self.switch, call, ctx, haest).await);
        }
        if self.is_on() && !call.read_only && !self.planning_tools.contains(&call.name) {
            return Ok(Before::Deny(format!(
                "plan mode is on: {} changes things. Finish the plan and hand it to ExitPlanMode for the human to approve.",
                call.name
            )));
        }
        Ok(Before::Pass)
    }
}
