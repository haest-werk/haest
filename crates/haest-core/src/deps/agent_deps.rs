//! [`AgentDeps`]: one agent's tools and system prompt, and what it shares.

use super::{SharedDeps, SystemPromptRef};
use crate::tool::ToolSourceRef;

/// Everything the loop needs: what [`Agent::new`](crate::Agent::new) takes.
/// An agent's own tools and system prompt, and what it runs on besides
/// ([`SharedDeps`]), which the agents of one conversation share.
///
/// [`AgentDeps::new`] takes what the conversation runs on (a [`SharedDeps`]:
/// models, a working directory, a workspace) and the agent's own tools and
/// system prompt, each as a plain value; the `with_*` setters set the rest,
/// the shared slots included. Cheap to clone. The loop reads the tools and
/// the prompt again before every model call, so a source that changes
/// behind its handle is seen at the next call.
///
/// # Examples
///
/// ```
/// use haest_core::{
///     AgentDeps, ModelError, ResolvedModel, SharedDeps, ShutWorkspace, Tools, TurnCaps,
/// };
///
/// // A resolver that serves nothing; a host plugs in haest-providers' registry.
/// let models = |spec: &str| -> Result<ResolvedModel, ModelError> {
///     Err(ModelError::BadSpec { spec: spec.into() })
/// };
/// let shared = SharedDeps::new(models, "/project", ShutWorkspace);
/// let deps = AgentDeps::new(shared, Tools::new(), "You are terse.")
///     .with_turn_caps(TurnCaps { max_turn_steps: 10, ..TurnCaps::default() });
/// assert_eq!(deps.shared().cwd(), std::path::Path::new("/project"));
/// ```
#[derive(Clone, Debug)]
pub struct AgentDeps {
    tools: ToolSourceRef,
    system_prompt: SystemPromptRef,
    /// `pub(super)`: `shared.rs` forwards each shared setter onto it.
    pub(super) shared: SharedDeps,
    subagent: Option<String>,
}

impl AgentDeps {
    /// An agent of the conversation `shared` runs on, with its own `tools`
    /// and `system_prompt`. A subagent is built the same way, from its
    /// parent's [`shared`](Self::shared).
    pub fn new(
        shared: SharedDeps,
        tools: impl Into<ToolSourceRef>,
        system_prompt: impl Into<SystemPromptRef>,
    ) -> Self {
        Self {
            tools: tools.into(),
            system_prompt: system_prompt.into(),
            shared,
            subagent: None,
        }
    }

    /// Which subagent this agent is, by its id; None for the
    /// conversation's own agent. Each of its tool calls carries it
    /// ([`ToolContext::subagent`](crate::ToolContext::subagent)).
    pub fn subagent(&self) -> Option<&str> {
        self.subagent.as_deref()
    }

    /// These deps for the subagent `id`: the id the agent tools give it,
    /// which its events go out under (a host's stream, haest-tools'
    /// `SubagentEvent`). Two agents' calls may share an id, a provider
    /// that numbers its calls per answer gives every answer `call_0`, so
    /// a call is told apart by its subagent and its id.
    #[must_use]
    pub fn with_subagent(mut self, id: impl Into<String>) -> Self {
        self.subagent = Some(id.into());
        self
    }

    /// The routing key an agent on these deps sends when its options name
    /// none: the conversation's ([`SharedDeps::routing_key`]), with a
    /// subagent's id after it, so a subagent's prompt cache routes with
    /// itself and not with its parent's. The one place a child's key is
    /// derived (T143): every agent built on the conversation's deps routes.
    pub(crate) fn routing_key(&self) -> Option<String> {
        let key = self.shared.routing_key()?;
        Some(match &self.subagent {
            Some(id) => format!("{key}/{id}"),
            None => key.to_string(),
        })
    }

    /// The tools: which to advertise, and which a call may run.
    pub fn tools(&self) -> &ToolSourceRef {
        &self.tools
    }

    /// The system prompt, built again before every model call.
    pub fn system_prompt(&self) -> &SystemPromptRef {
        &self.system_prompt
    }

    /// The models, the workspace, the host's hooks and the rest.
    pub fn shared(&self) -> &SharedDeps {
        &self.shared
    }

    /// These deps with `tools`.
    #[must_use]
    pub fn with_tools(mut self, tools: impl Into<ToolSourceRef>) -> Self {
        self.tools = tools.into();
        self
    }

    /// These deps with `system_prompt`.
    #[must_use]
    pub fn with_system_prompt(mut self, system_prompt: impl Into<SystemPromptRef>) -> Self {
        self.system_prompt = system_prompt.into();
        self
    }
}

// Every `SharedDeps` setter is on `AgentDeps` too, from the one list in
// `shared.rs`.
