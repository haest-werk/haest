//! What a subagent's agent is built on: the conversation's prompt, hooks,
//! tool services and turn caps, each changed for a child.

use async_trait::async_trait;
use haest_core::{
    Agent, AgentHooks, AgentHooksRef, AssistantMessage, BoxError, SharedDeps, SystemPrompt,
    TurnOutcome,
    caps::{TurnCaps, TurnCapsSource, TurnCapsSourceRef},
    compaction::CompactionResult,
    messages::{MediaPart, Message},
    provider::{Effort, ProviderRequestShape},
    tool::{InnerCallEvent, ToolServices, ToolServicesRef, ToolSourceRef},
};
use tokio_util::sync::CancellationToken;

use super::super::{
    InstructionFiles, MemberCaps, SubagentEvent, SubagentParentRef,
    budget::{Reach, usd_now},
};

/// A member's own deps (a host's run's), routing by the conversation's key
/// and caching by its policy where they name none (T143, T152).
pub(in crate::agents) fn or_conversations(
    mut own: SharedDeps,
    conversation: &SharedDeps,
) -> SharedDeps {
    if own.routing_key().is_none()
        && let Some(key) = conversation.routing_key()
    {
        own = own.with_routing_key(key);
    }
    if own.cache_policy().is_none()
        && let Some(policy) = conversation.cache_policy()
    {
        own = own.with_cache_policy(policy.clone());
    }
    own
}

/// The parent's system prompt for this agent's model and tools, then its note.
pub(in crate::agents) struct ChildPrompt {
    pub parent: SubagentParentRef,
    pub model_spec: String,
    pub tools: ToolSourceRef,
    pub note: String,
    /// Whether its prompt leaves out the instruction files
    /// ([`SpawnInput::omit_context`](crate::SpawnInput::omit_context)).
    pub files: InstructionFiles,
}

#[async_trait]
impl SystemPrompt for ChildPrompt {
    async fn system_prompt(&self) -> String {
        let base = self
            .parent
            .system_prompt(&self.model_spec, &self.tools.tools(), self.files)
            .await;
        format!("{base}\n\n{}", self.note)
    }

    async fn request_shape(&self, effort: Option<Effort>) -> ProviderRequestShape {
        self.parent
            .request_shape(&self.model_spec, &self.tools.tools(), self.files, effort)
            .await
    }
}

/// The conversation's hooks for a subagent: what the human must hear still
/// reaches them, naming the subagent, but its messages are not the
/// conversation's (nothing persisted, no compaction).
pub(in crate::agents) struct ChildHooks {
    pub hooks: AgentHooksRef,
    /// The subagent's name.
    pub name: String,
}

/// The conversation's services for a subagent's tools: the calls they make
/// go to its own card.
pub(in crate::agents) struct ChildServices {
    pub services: ToolServicesRef,
    pub parent: SubagentParentRef,
    pub id: String,
}

/// The conversation's turn caps, with a subagent's own spend, steps and time.
pub(in crate::agents) struct ChildCaps {
    pub caps: TurnCapsSourceRef,
    pub subagent: MemberCaps,
    /// Set for one started under a temporary USD cap.
    pub temporary: Option<TemporaryUsd>,
}

/// The human's temporary USD cap a subagent started under: it ends for the
/// subagent too, so the cap in force is asked at each step.
pub(in crate::agents) struct TemporaryUsd {
    pub parent: SubagentParentRef,
    /// The temporary cap itself.
    pub started: f64,
    /// The setting's cap, where the human has none.
    pub setting: f64,
    /// Its budget may go above the setting's cap.
    pub may_exceed: bool,
}

impl TemporaryUsd {
    fn now(&self, own: f64) -> f64 {
        let human = self.parent.subagent_usd();
        let cap = human.map_or(self.setting, |human| human.usd);
        usd_now(own, self.started, cap, Reach::of(self.may_exceed, human))
    }
}

#[warn(clippy::missing_trait_methods)]
impl TurnCapsSource for ChildCaps {
    fn turn_caps(&self, spec: &str) -> Option<TurnCaps> {
        let base = self.caps.turn_caps(spec).unwrap_or_default();
        let own = self.subagent.usd;
        Some(TurnCaps {
            max_turn_usd: (self.temporary.as_ref()).map_or(own, |t| t.now(own)),
            max_turn_steps: self.subagent.steps,
            max_turn_time: self.subagent.time,
            subagent: true,
            ..base
        })
    }
}

#[async_trait]
#[warn(clippy::missing_trait_methods)]
impl ToolServices for ChildServices {
    async fn publish(&self, data: Vec<u8>, media_type: &str) -> Option<String> {
        self.services.publish(data, media_type).await
    }
    fn on_inner_call(&self, ev: InnerCallEvent) {
        self.parent
            .on_subagent(&self.id, SubagentEvent::InnerCall(ev));
    }
    fn debug(&self, message: &str) {
        self.services.debug(message);
    }
}

#[async_trait]
#[warn(clippy::missing_trait_methods)]
impl AgentHooks for ChildHooks {
    /// Not the conversation's message: nothing is persisted.
    fn on_message(&self, _msg: &Message) {}
    /// Not the conversation's history: nothing is persisted.
    fn on_compaction(&self, _result: &CompactionResult) {}
    /// Not the conversation's history: the conversation's hook (compaction)
    /// is not run on it.
    async fn before_model_call(
        &self,
        _agent: &mut Agent,
        _cancel: &CancellationToken,
    ) -> Result<(), BoxError> {
        Ok(())
    }
    /// Not the conversation's answer: what the conversation's hook does with
    /// one (refuse it, steer, switch models) was meant for its own agent.
    async fn after_model_call(
        &self,
        _agent: &mut Agent,
        _answer: &AssistantMessage,
        _cancel: &CancellationToken,
    ) -> Result<(), BoxError> {
        Ok(())
    }
    /// Not the conversation's turn: a check that keeps the conversation's
    /// turn going would hold every subagent's to it too.
    async fn before_turn_end(
        &self,
        _agent: &mut Agent,
        _outcome: &TurnOutcome,
        _cancel: &CancellationToken,
    ) -> Result<Option<String>, BoxError> {
        Ok(None)
    }
    /// Nothing wakes a subagent's run once its turn ends: its run is that
    /// one turn, and what it started tells it only while it runs (its
    /// background jobs and Monitors, a background subagent of its own),
    /// then main ([`SubagentHub`](crate::SubagentHub)); a Code program's
    /// report goes to main always. So its text reply is a real end, and its
    /// model's gets the quiet nudge (T142).
    fn can_wake(&self) -> bool {
        false
    }
    /// Nothing persisted, so nothing to flush before its tools' effects.
    async fn before_effects(&self) {}
    async fn attach_media(
        &self,
        text: &str,
        cancel: &CancellationToken,
    ) -> (Vec<MediaPart>, Vec<String>) {
        self.hooks.attach_media(text, cancel).await
    }
    fn on_media_withheld(&self, parts: &[MediaPart], model: &str) {
        self.hooks.on_media_withheld(parts, model);
    }
    fn on_effort_fitted(&self, model: &str, used: Effort) {
        self.hooks.on_effort_fitted(model, used);
    }
    /// Said as the subagent's: a keep-warm ping of its cache that stopped
    /// reads as main's otherwise (T154 review C6).
    fn on_warning(&self, text: &str) {
        let name = &self.name;
        self.hooks
            .on_warning(&format!("Subagent \"{name}\": {text}"));
    }
}
