//! What runs before each of main's model calls, in Freehand's order: the
//! history from before an edit the API rejected put back, or else the
//! model's edit of its history file taken (history.rs); a full window
//! summarised (compact.rs); the step note (meter.rs); and last, once the
//! mods' `model.before` ran too, main's history written to the file
//! ([`MainHooks`]), so the file holds what the call sends. And what main's
//! system prompt says of the two ([`RuntimeHooks::prompt_note`]).

use std::time::Instant;

use async_trait::async_trait;
use haest_core::{
    Agent, AgentHooks, AssistantMessage, Effort, TurnOutcome, compaction::CompactionResult,
    compaction::needs_compaction, error::BoxError, messages::MediaPart, messages::Message,
};
use haest_mods::{ModLoopHooks, Mods};
use tokio_util::sync::CancellationToken;

use super::{Compact, RuntimeHooks, compact::compaction_failed, history, meter};

impl RuntimeHooks {
    /// What main's system prompt says of the history file and the meter;
    /// None with neither on.
    pub(crate) fn prompt_note(&self) -> Option<String> {
        let history = self.history_path().map(history::prompt_note);
        let meter = (self.0.meter.as_ref()).map(|_| meter::PROMPT_NOTE.to_string());
        let parts: Vec<String> = history.into_iter().chain(meter).collect();
        (!parts.is_empty()).then(|| parts.join(" "))
    }

    /// Every step before main's model call but the write of the history
    /// file, which [`MainHooks`] makes after the mods. A summary that fails
    /// ends the turn: tried again before every call it would cost two
    /// summary calls a step.
    pub(super) async fn before_call(
        &self,
        agent: &mut Agent,
        cancel: &CancellationToken,
    ) -> Result<(), BoxError> {
        let replaced = self.restore_rejected(agent) || self.adopt_edit(agent).await;
        // The last answer measured the history before it was replaced: the
        // check waits for the next answer, or it would summarise what the
        // model just cut down itself.
        if !replaced && needs_compaction(agent.history(), &self.compaction_for(agent.model_spec()))
        {
            let done = self.compact_now(agent, cancel, Compact::Auto).await;
            done.map_err(|e| compaction_failed(&e))?;
        }
        self.step_note(agent, Instant::now());
        Ok(())
    }
}

/// Main's loop hooks: the mods' ([`ModLoopHooks`]) over the runtime's, and,
/// before each model call, main's history written to its file after both,
/// so a mod's change to the history in its `model.before` (a compaction,
/// say) is in the file too. A subagent's loop never asks them.
pub(crate) struct MainHooks {
    loop_hooks: ModLoopHooks,
    hooks: RuntimeHooks,
}

impl MainHooks {
    /// `hooks`, with `mods`' loop events after them.
    pub(crate) fn new(hooks: RuntimeHooks, mods: Mods) -> Self {
        Self {
            loop_hooks: ModLoopHooks::new(hooks.clone(), mods),
            hooks,
        }
    }
}

#[async_trait]
#[warn(clippy::missing_trait_methods)]
impl AgentHooks for MainHooks {
    fn on_message(&self, msg: &Message) {
        self.loop_hooks.on_message(msg);
    }

    fn on_compaction(&self, result: &CompactionResult) {
        self.loop_hooks.on_compaction(result);
    }

    async fn before_model_call(
        &self,
        agent: &mut Agent,
        cancel: &CancellationToken,
    ) -> Result<(), BoxError> {
        self.loop_hooks.before_model_call(agent, cancel).await?;
        self.hooks.write_history(agent).await;
        Ok(())
    }

    async fn after_model_call(
        &self,
        agent: &mut Agent,
        answer: &AssistantMessage,
        cancel: &CancellationToken,
    ) -> Result<(), BoxError> {
        self.loop_hooks
            .after_model_call(agent, answer, cancel)
            .await
    }

    async fn before_turn_end(
        &self,
        agent: &mut Agent,
        outcome: &TurnOutcome,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, BoxError> {
        self.loop_hooks
            .before_turn_end(agent, outcome, cancel)
            .await
    }

    async fn attach_media(
        &self,
        text: &str,
        cancel: &CancellationToken,
    ) -> (Vec<MediaPart>, Vec<String>) {
        self.loop_hooks.attach_media(text, cancel).await
    }

    fn on_media_withheld(&self, parts: &[MediaPart], model: &str) {
        self.loop_hooks.on_media_withheld(parts, model);
    }

    fn on_effort_fitted(&self, model: &str, used: Effort) {
        self.loop_hooks.on_effort_fitted(model, used);
    }

    async fn before_effects(&self) {
        self.loop_hooks.before_effects().await;
    }

    fn on_warning(&self, text: &str) {
        self.loop_hooks.on_warning(text);
    }
}
