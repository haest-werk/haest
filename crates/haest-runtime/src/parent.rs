//! Subagents: the library's `SubagentHub` over this conversation. A
//! subagent gets the conversation's deps, the
//! mod-wrapped base tools (Code included) behind its own deferral, the system
//! prompt for ITS model and tools plus what the mods append, and runs on the
//! `subagent_model` setting's model (else the conversation's current one) and
//! the conversation's effort unless the call names a model. Its life goes to
//! the [`Ui`](crate::Ui).

use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use haest_core::{
    Effort, SharedDeps, SystemPrompt, ToolRef, ToolSourceRef, Tools, caps::SubagentCaps,
    deferred_tools::ToolDeferral, fs::FsRef, provider::ProviderRequestShape, tool::ToolSource,
};
use haest_mods::{ModSystemPrompt, Mods};
use haest_providers::{Alias, ModelAliases};
use haest_tools::{
    AGENT_TOOLS, AgentError, AgentToolOptions, HumanUsd, Inbox, InstructionFiles, JobHub, Member,
    MemberStart, Sidechains, SubagentEvent, SubagentHub, SubagentParent, subagent_note,
};
use tokio_util::sync::CancellationToken;

use crate::{
    RuntimeHooks,
    compat::Compat,
    inbox::InboxSender,
    prompt::{AgentPrompt, RuntimePrompt},
    tools::WrappedTools,
    worktrees::{self, Worktrees},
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
    /// The `claude-code` compat surface, when the snapshot has the model.
    pub(crate) compat: Option<Compat>,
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
    /// The git worktrees of the subagents that asked for one (T198).
    pub(crate) worktrees: Worktrees,
    /// Where the session's files are: the ended subagents' histories go
    /// beside the session's own ([`sidechains`](SubagentParent::sidechains)).
    pub(crate) fs: FsRef,
    /// The rules that hear of a subagent's end (`on: session`).
    #[cfg(feature = "automations")]
    pub(crate) automations: Option<crate::automations::AgentEnds>,
    /// The model aliases: the Agent tool's `model` names the ones a
    /// subagent can run on now, and those whose provider was never tried
    /// ([`usable_aliases`](Self::usable_aliases)).
    pub(crate) aliases: ModelAliases,
    /// Each alias, as the Agent tool was last listed with it, and whether
    /// the tool names it.
    pub(crate) usable: Mutex<Vec<(Alias, bool)>>,
}

impl RuntimeParent {
    /// The aliases the Agent tool names, by name, each kept named while it
    /// is unchanged. The first listing, and each after the aliases change
    /// (`/alias`, `/unalias`), tells every alias not kept named from what
    /// the models already know
    /// ([`peek_model_spec_for`](haest_core::ModelResolver::peek_model_spec_for)),
    /// on the model a subagent starts on: named unless that says no
    /// provider here serves it. One it cannot tell about (its provider
    /// never tried) is named: a subagent sent to it fails with the reason,
    /// where leaving it out would hide every alias of a provider the
    /// conversation has not used yet. So one found unusable before is named
    /// again once a `/model` has found its key. A resolver on the trait's
    /// default peek (a host's own that knows no names) names none: it
    /// cannot tell any without building a provider. The tool is listed before every model call and in every
    /// inventory a peer asks, and a key command may wait for a touch, so
    /// listing it never builds a provider or asks for a key. Its text stays
    /// the same from call to call while the aliases do, and a key that
    /// fails for a moment does not move the cached prompt.
    fn usable_aliases(&self) -> Vec<String> {
        let aliases = self.aliases.aliases();
        let mut usable = self.usable.lock().unwrap_or_else(PoisonError::into_inner);
        if !usable.iter().map(|(was, _)| was).eq(&aliases) {
            let ((current, _), models) = (self.default_model(), self.deps.models());
            // GUARD, not a resolution: the contract on
            // `ModelResolver::peek_model_spec_for` says a resolver that
            // knows names tells a spec as itself; the default tells
            // nothing, not even that, and then no alias is named.
            let knows_names = matches!(models.peek_model_spec_for(&current, None), Ok(Some(_)));
            let named = |a: &Alias| match usable.iter().find(|(was, _)| was == a) {
                Some((_, true)) => true,
                _ => knows_names && models.peek_model_spec_for(a.name(), Some(&current)).is_ok(),
            };
            // Collected first: `named` reads the list it replaces.
            let now = (aliases.into_iter())
                .map(|a| {
                    let named = named(&a);
                    (a, named)
                })
                .collect();
            *usable = now;
        }
        let named = usable.iter().filter(|(_, named)| *named);
        named.map(|(a, _)| a.name().to_owned()).collect()
    }

    /// The hub, capped by the settings' `subagents` (how deep they nest, how
    /// many run at once, each one's spend, steps and time). The Agent tool
    /// offers `omit_context` only when `context` names instruction files:
    /// with none there is nothing to leave out (T157); and `isolation` only
    /// on the real disk (T198).
    pub(crate) fn hub(self) -> SubagentHub {
        let s = self.hooks.settings();
        let caps = SubagentCaps {
            omit_context: s.subagents.omit_context && !s.context.is_empty(),
            isolation: s.subagents.isolation && self.worktrees.real().is_ok(),
            ..s.subagents
        };
        SubagentHub::new(self, caps)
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

    /// The one kind haest has is an automation's: a read-only agent has the
    /// tools that change nothing.
    #[cfg(feature = "automations")]
    fn subagent_tools(&self, subagent_type: Option<&str>) -> Tools {
        let tools = self.base_tools();
        if self.has_agent_tools(subagent_type) {
            return tools;
        }
        tools.into_iter().filter(|t| t.read_only()).collect()
    }

    #[cfg(feature = "automations")]
    fn has_agent_tools(&self, subagent_type: Option<&str>) -> bool {
        subagent_type != Some(crate::automations::READ_ONLY)
    }

    fn subagent_note(&self, member: &MemberStart) -> String {
        let note = subagent_note(member);
        let main = &self.hooks.settings().cwd;
        let place = member
            .cwd
            .as_deref()
            .and_then(|cwd| worktrees::note(cwd, main));
        let place = place.unwrap_or_default();
        if self.has_agent_tools(member.input.subagent_type.as_deref()) {
            return note + &place;
        }
        // It has no SendMessage to be told of.
        let note = note.split("Messages from other agents").next();
        format!(
            "{}You can only read: you have no tool that changes a file, runs a command or starts an agent. When the task needs one, say so in your answer.{place}",
            note.unwrap_or_default()
        )
    }

    /// One that asks for a git worktree of its own, or whose starter works
    /// in one, works there (T198); any other as the hub runs it.
    async fn start_member(
        &self,
        start: &MemberStart,
        cancel: &CancellationToken,
    ) -> Result<Member, AgentError> {
        self.worktrees.member(start, cancel).await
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

    async fn request_shape(
        &self,
        model_spec: &str,
        tools: &[ToolRef],
        files: InstructionFiles,
        effort: Option<Effort>,
    ) -> ProviderRequestShape {
        let prompt = AgentPrompt {
            prompt: self.prompt.clone(),
            model_spec: Some(model_spec.to_string()),
            tools: Tools::from(tools.to_vec()).into(),
            prompt_note: None,
            files,
        };
        ModSystemPrompt::new(prompt, self.mods.clone())
            .request_shape(effort)
            .await
    }

    /// The `subagent_model` setting's model, else main's current one.
    fn default_model(&self) -> (String, Option<Effort>) {
        (self.hooks.subagent_default_spec(), self.hooks.effort())
    }

    fn subagent_usd(&self) -> Option<HumanUsd> {
        self.hooks.human_agent_usd()
    }

    fn jobs(&self) -> Option<JobHub> {
        self.jobs.clone()
    }

    /// `<session id>.d/agents/` beside the session file, the session as it is
    /// now (a fresh conversation is another one).
    fn sidechains(&self) -> Option<Sidechains> {
        let dir = self.hooks.store().path().with_extension("d").join("agents");
        Some(Sidechains::new(self.fs.clone(), dir))
    }

    /// The Agent tool teaches delegating with `tool_guidance` on. Its
    /// `model` parameter names the `subagent_model` setting's model when
    /// one is set, and the aliases a subagent can run on now; with neither
    /// it reads as haest's own.
    fn agent_tool_options(&self) -> AgentToolOptions {
        let s = self.hooks.settings();
        let options = AgentToolOptions::default().with_guidance(s.tool_guidance);
        let usable = self.usable_aliases();
        if usable.is_empty() && s.subagent_model_spec.is_none() {
            return options;
        }
        let default = match &s.subagent_model_spec {
            Some(spec) => format!("{spec}: name your own model for work that needs it"),
            None => "yours".into(),
        };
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
        let refused = &self.tools.refused;
        match self.compat {
            Some(compat) => {
                let deferral = compat.deferral(self.hooks.settings().deferred_tools);
                compat.deferred(refused, tools.into(), deferral)
            }
            None => {
                let deferral = ToolDeferral::new(self.hooks.settings().deferred_tools);
                refused.deferred(tools, deferral)
            }
        }
    }

    fn on_activity(&self, ids: &[String]) {
        self.hooks.ui().subagents_running(ids);
    }

    fn on_subagent(&self, id: &str, event: SubagentEvent) {
        #[cfg(feature = "automations")]
        if let Some(automations) = &self.automations {
            automations.heard(id, &event);
        }
        self.hooks.ui().subagent(id, &event);
    }
}
