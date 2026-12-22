//! SUBAGENTS: Agent / SendMessage / StopAgent, and the hub that runs them.
//! The crate docs ("Subagents") say how they work; [`AgentDirectory`] is the
//! plug point.

mod budget;
mod error;
mod events;
mod hub;
mod member;
mod members;
mod options;
mod parent;
mod run;
mod schema;
mod sidechain;
#[cfg(test)]
mod tests;
mod tools;

use std::path::PathBuf;

use async_trait::async_trait;
use haest_core::{caps::SubagentCaps, tool::ToolContext};
use tokio_util::sync::CancellationToken;

pub use budget::SubagentBudget;
pub use error::AgentError;
pub use events::{AgentMessage, Sender, SubagentEvent};
pub(crate) use hub::WeakHub;
pub use hub::{Halted, SubagentHub};
pub use member::{Ending, Left, Member, MemberCaps, MemberEnd, MemberRun, MemberStart, Spend};
pub use options::{AgentToolOptions, SubagentTypes};
pub use parent::{HumanUsd, InstructionFiles, SubagentParent, SubagentParentRef};
pub use run::subagent_note;
pub(crate) use run::wall_clock;
pub use schema::SCHEMA_RETRIES;
pub use sidechain::Sidechains;
pub use tools::{AGENT_TOOLS, agent_tools, task_stop_tool};

/// The conversation's own agent.
pub const MAIN_AGENT: &str = "main";

/// An agent as the tools know it: its address and how deep it runs (main = 0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRef {
    /// Its address: [`MAIN_AGENT`], or a subagent's unique name.
    pub name: String,
    /// How many spawns deep it runs: main is 0, its subagents 1.
    pub depth: u32,
}

impl AgentRef {
    /// The conversation's own agent.
    pub fn main() -> Self {
        Self {
            name: MAIN_AGENT.into(),
            depth: 0,
        }
    }
}

haest_core::word_enum! {
    /// Where a subagent works instead of its starter's own directory (the
    /// Agent tool's `isolation`, in Claude Code's words).
    ///
    /// ```
    /// use haest_tools::Isolation;
    ///
    /// assert_eq!("worktree".parse(), Ok(Isolation::Worktree));
    /// ```
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum Isolation ("isolation") {
        /// A git worktree of its own, made from the last commit.
        Worktree = "worktree",
    }
}

/// One Agent call, in the common agent-tool keys (`description`, `prompt`,
/// `name`, `model`, `run_in_background`), so every model already knows it.
///
/// A host that spawns one itself builds it with [`SpawnInput::new`] and the
/// setters; the Agent tool reads one from the model's call.
///
/// ```
/// use haest_tools::SpawnInput;
///
/// let input = SpawnInput::new("List every TODO under src/ with its file and line.")
///     .with_description("find the TODOs")
///     .with_subagent_type("explore")
///     .with_omit_context(true)
///     .with_background(true);
/// assert!(input.background);
/// assert_eq!(input.subagent_type.as_deref(), Some("explore"));
/// assert_eq!(input.omit_context, Some(true));
/// assert_eq!(input.name, None, "the hub names it from the description");
///
/// // A host holding an `Option` sets what it has.
/// let asked: Option<&str> = Some("todo-finder");
/// let input = match asked {
///     Some(name) => input.with_name(name),
///     None => input,
/// };
/// assert_eq!(input.name.as_deref(), Some("todo-finder"));
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct SpawnInput {
    /// A short label for the task (3-5 words).
    pub description: String,
    /// The complete brief: the subagent sees nothing else of the conversation.
    pub prompt: String,
    /// The address the caller asked for; the hub makes one from the
    /// description when None, and keeps names unique.
    pub name: Option<String>,
    /// `provider:model`; None = the conversation's own.
    pub model_spec: Option<String>,
    /// `run_in_background`: return at once; the answer arrives as a message.
    pub background: bool,
    /// One of the host's [`SubagentTypes`] (the named one, else its default);
    /// None when the host has none. The default [`SubagentHub`] builds the
    /// subagent from that kind's tools ([`SubagentParent::subagent_tools`]).
    pub subagent_type: Option<String>,
    /// The call's `omit_context` (T157): true leaves the instruction files
    /// (`AGENTS.md`, `CLAUDE.md`) the `context` setting names out of the
    /// subagent's system prompt, false keeps them, None says nothing and
    /// the kind decides ([`SubagentTypes::omits_context`]; else they stay).
    /// The Agent tool sets it only when it offers the parameter
    /// ([`AgentToolOptions::with_omit_context`]). The default
    /// [`SubagentHub`] settles it before the member starts, so the host's
    /// [`start_member`](SubagentParent::start_member) reads a `Some`, and a
    /// member that is resumed or restored keeps it.
    pub omit_context: Option<bool>,
    /// Where it works, when not where its starter does (T198). The host
    /// makes the place
    /// ([`start_member`](SubagentParent::start_member) names it as
    /// [`MemberRun::cwd`]); the default [`SubagentHub`] refuses the call
    /// where the host names none. A member that is resumed or restored
    /// comes with [`MemberStart::cwd`] instead.
    pub isolation: Option<Isolation>,
    /// The call's `budget`, each value already within the caps (or above
    /// them, for main under
    /// [`SubagentBudgets::Main`](haest_core::caps::SubagentBudgets::Main));
    /// None when budgets are off ([`AgentToolOptions::with_budget_caps`]).
    /// The default hub runs the subagent under it and holds its USD on the
    /// conversation's ledger while it runs; a host's own directory applies
    /// it as it sees fit.
    pub budget: Option<SubagentBudget>,
    /// A JSON Schema for the answer (the Agent tool's `schema`, which only a
    /// Code program passes): the subagent is told to end with one JSON value
    /// that matches it, and told what is wrong and asked again, at most
    /// twice ([`AgentToolOptions::with_schema_retries`]), when its answer
    /// does not. The default [`SubagentHub`] hands the value back in
    /// [`SpawnOutcome::value`]; a host's own directory fills that itself, or
    /// the call fails. A foreground call only: the hub refuses it in the
    /// background ([`AgentError::Refused`]), and refuses one with a `type`
    /// JSON Schema does not have, at any depth or where a local `$ref`
    /// points, before the member starts.
    pub schema: Option<serde_json::Value>,
}

impl SpawnInput {
    /// A call with this brief (`prompt`) and nothing else: no description,
    /// the conversation's model, in the foreground.
    pub fn new(prompt: impl Into<String>) -> Self {
        Self {
            prompt: prompt.into(),
            ..Self::default()
        }
    }

    /// The same, with a short label for the task (3-5 words).
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// The same, asking for this address (without one, the hub makes one
    /// from the description).
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// The same, on this `provider:model` (without one, the conversation's own).
    #[must_use]
    pub fn with_model_spec(mut self, model_spec: impl Into<String>) -> Self {
        self.model_spec = Some(model_spec.into());
        self
    }

    /// The same, of this one of the host's [`SubagentTypes`] (without one,
    /// the default).
    #[must_use]
    pub fn with_subagent_type(mut self, subagent_type: impl Into<String>) -> Self {
        self.subagent_type = Some(subagent_type.into());
        self
    }

    /// The same, leaving the instruction files out of the subagent's system
    /// prompt (`true`) or keeping them (`false`), whatever its kind says
    /// ([`SubagentTypes::omits_context`]). For a self-contained, read-only
    /// task whose brief carries everything it needs; never for one that edits
    /// files, builds, runs tests or commits, since the instruction files hold
    /// the rules for those.
    #[must_use]
    pub fn with_omit_context(mut self, omit_context: bool) -> Self {
        self.omit_context = Some(omit_context);
        self
    }

    /// The same, in a place of its own (without this, where its starter works).
    #[must_use]
    pub fn with_isolation(mut self, isolation: Isolation) -> Self {
        self.isolation = Some(isolation);
        self
    }

    /// The same, under this budget (without one, the caps alone).
    #[must_use]
    pub fn with_budget(mut self, budget: SubagentBudget) -> Self {
        self.budget = Some(budget);
        self
    }

    /// The same, in the background (`true`): the call returns at once and
    /// the answer arrives as a message. In the foreground by default.
    #[must_use]
    pub fn with_background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }

    /// The same, its answer one JSON value that matches `schema` (a JSON
    /// Schema) and handed back as [`SpawnOutcome::value`].
    #[must_use]
    pub fn with_schema(mut self, schema: serde_json::Value) -> Self {
        self.schema = Some(schema);
        self
    }
}

/// What a spawn hands back to the caller's turn.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SpawnOutcome {
    /// The agent's final answer (or, in the background, that it started).
    pub text: String,
    /// What it spent, already charged to the ledger by its own loop.
    pub cost_usd: f64,
    /// EXPERIMENTAL: the member's run is kept, and its call recorded it
    /// ([`AgentDirectory::spawn_in`] in a durable run): when the caller's run
    /// is suspended while it runs, the Agent call is left open
    /// ([`ToolOutput::open_if_suspended`](haest_core::tool::ToolOutput::open_if_suspended))
    /// and its resume goes on with the member. False by default.
    pub resumable: bool,
    /// The answer as the JSON value that matches the call's
    /// [`schema`](SpawnInput::schema), when it had one and the answer did;
    /// None without a schema. Without one, `text` says why: the default
    /// hub's opens with "No answer that matches the schema." when the
    /// answer was checked and did not match, and is how the member ended
    /// (stopped, failed) when it never answered.
    pub value: Option<serde_json::Value>,
    /// How the agent's turn ended. The Agent call comes back to its parent
    /// as an error result when it was cut off or failed
    /// ([`Ending::stopped_early`]: a cap, a wind-down, a failure, a crash), so the
    /// parent's loop and a host see that it did not finish; a stop the
    /// parent asked for is a result like any other. [`Ending::Answered`] by
    /// default.
    pub ending: Ending,
    /// The directory of its own the agent worked in, when it is kept because
    /// there is work in it ([`MemberRun::closing`]); `text` says so too.
    pub left: Option<PathBuf>,
}

impl SpawnOutcome {
    /// The answer `text`, having spent `cost_usd`.
    pub fn new(text: impl Into<String>, cost_usd: f64) -> Self {
        Self {
            text: text.into(),
            cost_usd,
            resumable: false,
            value: None,
            ending: Ending::Answered,
            left: None,
        }
    }

    /// The same, the agent's turn having ended as `ending`.
    #[must_use]
    pub fn with_ending(mut self, ending: Ending) -> Self {
        self.ending = ending;
        self
    }

    /// The same, the answer being `value` (the call's schema matched).
    #[must_use]
    pub fn with_value(mut self, value: serde_json::Value) -> Self {
        self.value = Some(value);
        self
    }
}

/// What the agent tools need from a hub. An Err is an [`AgentError`] (a cap,
/// an unknown name) the model corrects: it goes back as an input error.
///
/// [`SubagentHub`] is the default; a host with its own idea of a subagent
/// (one that runs elsewhere, with its own types) implements this and keeps
/// the tools ([`agent_tools`]). None of them is read-only:
///
/// | Tool | Kind | What it does |
/// |---|---|---|
/// | Agent | `task.spawn` | runs a subagent on a brief and returns its final answer (or, with `run_in_background`, returns at once; the answer arrives as a message) |
/// | SendMessage | `agent.unknown` | a message to `main` or a running subagent, read at its next step; with resumes on, main's to a subagent that ended, a new turn of it on its history |
/// | StopAgent | `agent.unknown` | stops a running subagent |
///
/// # Examples
///
/// A directory of the host's own: every subagent runs elsewhere, and its
/// answer comes back as the Agent call's result.
///
/// ```
/// use async_trait::async_trait;
/// use haest_core::{tool::{JsonMap, ToolContext}, workspace::ShutWorkspace};
/// use haest_tools::{
///     AgentDirectory, AgentError, AgentMessage, AgentRef, AgentToolOptions, SpawnInput,
///     SpawnOutcome, agent_tools,
/// };
/// use serde_json::json;
/// use tokio_util::sync::CancellationToken;
///
/// struct Remote;
///
/// #[async_trait]
/// impl AgentDirectory for Remote {
///     async fn spawn(
///         &self,
///         from: &AgentRef,
///         input: SpawnInput,
///         _cancel: &CancellationToken,
///     ) -> Result<SpawnOutcome, AgentError> {
///         // Here the host would run `input.prompt` somewhere.
///         let text = format!("{} asked: {}", from.name, input.description);
///         Ok(SpawnOutcome::new(text, 0.01))
///     }
///     fn deliver(&self, message: AgentMessage) -> Result<String, AgentError> {
///         Err(AgentError::UnknownAgent { name: message.to, running: vec!["main".into()] })
///     }
///     fn stop(&self, _name: &str) -> bool {
///         false
///     }
/// }
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), haest_core::error::BoxError> {
/// let tools = agent_tools(Remote, AgentRef::main(), AgentToolOptions::default());
/// let ctx = ToolContext::new("/", ShutWorkspace);
/// let input: JsonMap =
///     serde_json::from_value(json!({"description": "find the bug", "prompt": "Look at parse.rs."}))?;
/// let out = tools[0].execute(input, &ctx).await?;
/// assert_eq!(out.content, "main asked: find the bug");
/// // Its spend counts toward the caller's turn, never charged twice.
/// assert_eq!(out.child_cost_usd, Some(0.01));
/// # Ok(())
/// # }
/// ```
#[async_trait]
pub trait AgentDirectory: Send + Sync {
    /// Agent: run a subagent for `from`; `cancel` is the caller's turn (a
    /// foreground agent stops with it). The outcome's text is the Agent call's
    /// result, its cost the call's `child_cost_usd`.
    async fn spawn(
        &self,
        from: &AgentRef,
        input: SpawnInput,
        cancel: &CancellationToken,
    ) -> Result<SpawnOutcome, AgentError>;
    /// EXPERIMENTAL: Agent, as the Agent tool calls it: `ctx` is the call's
    /// own context, its turn's cancel, its durable run
    /// ([`ToolContext::run_key`], [`ToolContext::recorder`]) and what it
    /// recorded before a stop ([`ToolContext::resumed_records`]). Default:
    /// [`spawn`](Self::spawn) with the call's cancel, the run unused. The
    /// [`SubagentHub`] keeps a durable run's members in it, and goes on with
    /// one after a stop.
    ///
    /// # Errors
    ///
    /// As [`spawn`](Self::spawn).
    async fn spawn_in(
        &self,
        from: &AgentRef,
        input: SpawnInput,
        ctx: &ToolContext,
    ) -> Result<SpawnOutcome, AgentError> {
        self.spawn(from, input, ctx.cancel()).await
    }
    /// SendMessage: hand `message` to the agent it is for, and say what to
    /// tell its sender ([`Sender::Agent`], the agent that called the tool).
    /// The SendMessage tool refuses a message to its own sender itself. With
    /// [`AgentToolOptions::with_reopen`], the message carries the call's
    /// [`budget`](AgentMessage::budget), for a subagent it resumes.
    ///
    /// # Errors
    ///
    /// Why the agent it is for cannot take the message, which the sender
    /// reads: the [`SubagentHub`]'s are [`AgentError::UnknownAgent`] and
    /// [`AgentError::Finished`], and for a resume
    /// [`AgentError::ResumesUsedUp`], [`AgentError::Refused`] (a sender
    /// other than main) or what refuses a spawn (a cap, the budget).
    fn deliver(&self, message: AgentMessage) -> Result<String, AgentError>;
    /// TaskStop, agent side: stop the agent `name`; false when it is not running.
    fn stop(&self, name: &str) -> bool;
}

haest_core::plug_ref! {
    /// An [`AgentDirectory`], shared: what the agent tools speak to
    /// ([`agent_tools`]). Built from the directory itself (a
    /// [`SubagentHub`] clone, a host's own), or from an `Arc` of one.
    pub struct AgentDirectoryRef(dyn AgentDirectory);
}
