//! A handle on a hub that does not keep it alive: what a job hub routes its
//! notices through, and what a subagent's own agent tools speak to (T154: a
//! member kept with its agent would otherwise keep its hub, and the hub it).

use std::sync::Weak;

use async_trait::async_trait;
use haest_core::tool::ToolContext;
use tokio_util::sync::CancellationToken;

use super::{Inner, SubagentHub};
use crate::agents::{AgentDirectory, AgentError, AgentMessage, AgentRef, SpawnInput, SpawnOutcome};

/// A [`SubagentHub`] that does not keep it alive ([`SubagentHub::downgrade`]).
#[derive(Clone)]
pub(crate) struct WeakHub(pub(super) Weak<Inner>);

impl WeakHub {
    pub(crate) fn upgrade(&self) -> Option<SubagentHub> {
        self.0.upgrade().map(SubagentHub)
    }

    /// The hub, or why there is none: its conversation is gone.
    fn hub(&self) -> Result<SubagentHub, AgentError> {
        let gone = || AgentError::Refused("this conversation has ended".into());
        self.upgrade().ok_or_else(gone)
    }
}

/// The hub's own answers while it lives; a refusal once it is gone.
#[async_trait]
#[warn(clippy::missing_trait_methods)]
impl AgentDirectory for WeakHub {
    async fn spawn(
        &self,
        from: &AgentRef,
        input: SpawnInput,
        cancel: &CancellationToken,
    ) -> Result<SpawnOutcome, AgentError> {
        self.hub()?.spawn(from, input, cancel).await
    }

    async fn spawn_in(
        &self,
        from: &AgentRef,
        input: SpawnInput,
        ctx: &ToolContext,
    ) -> Result<SpawnOutcome, AgentError> {
        self.hub()?.spawn_in(from, input, ctx).await
    }

    fn deliver(&self, message: AgentMessage) -> Result<String, AgentError> {
        self.hub()?.deliver(message)
    }

    fn stop(&self, name: &str) -> bool {
        self.upgrade().is_some_and(|hub| hub.stop(name))
    }
}
