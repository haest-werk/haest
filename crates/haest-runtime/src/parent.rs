//! Subagents: the library's `SubagentHub` over this conversation. A
//! subagent gets the conversation's deps, the
//! mod-wrapped base tools (Code included) behind its own deferral, the system
//! prompt for ITS model and tools plus what the mods append, and runs on the
//! `subagent_model` setting's model (else the conversation's current one) and
//! the conversation's effort unless the call names a model. Its life goes to
//! the [`Ui`](crate::Ui).

use std::sync::Arc;

use async_trait::async_trait;
use haest_core::{
    Effort, SharedDeps, SystemPrompt, ToolRef, ToolSourceRef, Tools, caps::SubagentCaps,
    deferred_tools::ToolDeferral, error::report, fs::FsRef, tool::ToolSource,
};
use haest_mods::{ModSystemPrompt, Mods};
use haest_providers::ModelAliases;
use haest_tools::{
    AGENT_TOOLS, AgentError, AgentToolOptions, Inbox, InstructionFiles, JobHub, Member, MemberRun,
    MemberStart, Sidechains, SubagentEvent, SubagentHub, SubagentParent,
};
use tokio_util::sync::CancellationToken;

use crate::{
    RuntimeHooks,
    inbox::InboxSender,
    prompt::{AgentPrompt, RuntimePrompt},
    tools::WrappedTools,
};

/// The runtime's [`SubagentParent`]: what a conversation's subagents are
/// made from, behind its [`SubagentHub`].
///
/// [`build`](fn@crate::build) fills one in and [`hub`](Self::hub) turns it into
/// the hub, which is [`Runtime::subagents`](crate::Runtime::subagents) (the
/// parent itself is then the hub's).
pub(crate) struct RuntimeParent {
    /// The runtime's hooks: the settings' caps, the current model and
    /// effort, the [`Ui`](crate::Ui) a subagent's life goes to.
    pub(crate) hooks: RuntimeHooks,
    /// What every agent of the conversation runs on (models, workspace,
    /// hooks, ledger, ...); each agent's tools and prompt are its own.
    pub(crate) deps: SharedDeps,
    /// The tools a subagent starts from: every tool but the agent tools,
    /// inside the mods' hooks.
    pub(crate) tools: Arc<WrappedTools>,
    /// The system prompt's fixed parts; each subagent's names its own model
    /// and tools.
    pub(crate) prompt: Arc<RuntimePrompt>,
    /// The mods: their hooks wrap a subagent's tools and add to its prompt.
    pub(crate) mods: Mods,
    /// Where a subagent's message for main, or a background subagent's
    /// answer, goes.
    pub(crate) inbox: InboxSender,
    /// The conversation's background jobs: TaskStop stops them beside
    /// subagents (T94 S4).
    pub(crate) jobs: Option<JobHub>,
    /// Where the session's files are: the ended subagents' histories go
    /// beside the session's own ([`sidechains`](SubagentParent::sidechains)).
    pub(crate) fs: FsRef,
    /// The model aliases: the Agent tool's `model` names the ones a
    /// subagent can run on now.
    pub(crate) aliases: ModelAliases,
}

impl RuntimeParent {
    /// The aliases a subagent can run on now: each one some provider with a
    /// key serves, by name. Asked as the Agent tool is listed, so it shows
    /// what holds then (an `/alias` changes it).
    fn usable_aliases(&self) -> Vec<String> {
        let (current, _) = self.default_model();
        let models = self.deps.models();
        let aliases = self.aliases.aliases();
        let usable = aliases.into_iter().map(|a| a.name().to_owned());
        usable
            .filter(|name| models.model_spec_for(name, Some(&current)).is_ok())
            .collect()
    }

    /// The hub, capped by the settings' `subagents` (how deep they nest, how
    /// many run at once, each one's spend, steps and time). The Agent tool
    /// offers `omit_context` only when `context` names instruction files:
    /// with none there is nothing to leave out (T157).
    pub(crate) fn hub(self) -> SubagentHub {
        let s = self.hooks.settings();
        let caps = SubagentCaps {
            omit_context: s.subagents.omit_context && !s.context.is_empty(),
            ..s.subagents
        };
        SubagentHub::new(self, caps)
    }
}

/// A member that runs on the spec its call's model resolved to.
struct OnSpec(String);

impl MemberRun for OnSpec {
    fn model_spec(&self) -> Option<String> {
        Some(self.0.clone())
    }
}

#[warn(clippy::missing_trait_methods)]
impl Inbox for RuntimeParent {
    fn submit(&self, text: String) {
        self.inbox.submit(text);
    }
    fn submit_answer(&self, text: String) {
        self.inbox.submit_answer(text);
    }
}

#[async_trait]
impl SubagentParent for RuntimeParent {
    fn deps(&self) -> SharedDeps {
        self.deps.clone()
    }

    fn base_tools(&self) -> Tools {
        self.tools.tools()
    }

    async fn system_prompt(
        &self,
        model_spec: &str,
        tools: &[ToolRef],
        files: InstructionFiles,
    ) -> String {
        let prompt = AgentPrompt {
            prompt: self.prompt.clone(),
            model_spec: Some(model_spec.to_string()),
            tools: Tools::from(tools.to_vec()).into(),
            prompt_note: None,
            files,
        };
        ModSystemPrompt::new(prompt, self.mods.clone())
            .system_prompt()
            .await
    }

    /// The `subagent_model` setting's model, else main's current one.
    fn default_model(&self) -> (String, Option<Effort>) {
        let spec = (self.hooks.settings().subagent_model_spec.clone())
            .unwrap_or_else(|| self.hooks.model_spec());
        (spec, self.hooks.effort())
    }

    /// The Agent tool teaches delegating with `tool_guidance` on, and its
    /// `model` parameter names the `subagent_model` setting's model when one
    /// is set (haest's own text says a subagent gets the caller's).
    fn jobs(&self) -> Option<JobHub> {
        self.jobs.clone()
    }

    /// `<session id>.d/agents/` beside the session file, the session as it is
    /// now (a fresh conversation is another one).
    fn sidechains(&self) -> Option<Sidechains> {
        let dir = self.hooks.store().path().with_extension("d").join("agents");
        Some(Sidechains::new(self.fs.clone(), dir))
    }

    fn agent_tool_options(&self) -> AgentToolOptions {
        let s = self.hooks.settings();
        let options = AgentToolOptions::default().with_guidance(s.tool_guidance);
        let default = match &s.subagent_model_spec {
            Some(spec) => format!("{spec}: name your own model for work that needs it"),
            None => "yours".into(),
        };
        let usable = self.usable_aliases();
        let aliases = if usable.is_empty() {
            String::new()
        } else {
            format!(", or a model alias: {}", usable.join(", "))
        };
        options.with_model_description(format!(
            "provider:model to run it on{aliases} (optional; defaults to {default})"
        ))
    }

    /// The agent's fixed list behind its own deferral (ToolSearch loads per
    /// agent). Its Code tool calls its own agent tools `code_tools` allows,
    /// and runs nothing in the background (main's alone does). A call of a
    /// tool the session refused is answered as refused, as main's is.
    fn tool_source(&self, mut tools: Tools) -> ToolSourceRef {
        let agents: Tools = (tools.iter())
            .filter(|t| AGENT_TOOLS.contains(&t.name()))
            .cloned()
            .collect();
        if let Some(code) = self.tools.code_for(&agents, false, None)
            && tools.contains(code.name())
        {
            tools.push(code);
        }
        let deferral = ToolDeferral::new(self.hooks.settings().deferred_tools);
        let refused = &self.tools.refused;
        refused.deferred(tools, deferral)
    }

    /// The member runs on the spec its model stands for: a name the call
    /// gives (`haiku`) is resolved here, on the provider the subagent would
    /// run on otherwise where that one serves it. One that cannot be used
    /// is refused, with why.
    async fn start_member(
        &self,
        start: &MemberStart,
        _cancel: &CancellationToken,
    ) -> Result<Member, AgentError> {
        let (current, _) = self.default_model();
        let models = self.deps.models();
        let spec = (models.model_spec_for(&start.model_spec, Some(&current)))
            .map_err(|e| AgentError::Refused(report(&e)))?;
        Ok(Member::new(OnSpec(spec)))
    }

    fn on_activity(&self, ids: &[String]) {
        self.hooks.ui().subagents_running(ids);
    }

    fn on_subagent(&self, id: &str, event: SubagentEvent) {
        self.hooks.ui().subagent(id, &event);
    }
}
