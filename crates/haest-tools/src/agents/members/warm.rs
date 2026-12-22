//! T154: the table's side of a kept member's idle ticks (hub/warm.rs): the
//! task that keeps one warm, what a tick changed, and the models whose
//! provider takes no pre-warm.

use std::sync::Arc;

use haest_core::provider::Effort;
use tokio_util::sync::CancellationToken;

use super::{Kept, KeptAgent, Members, Moment};
use crate::agents::sidechain::Meta;

/// What the task that keeps one kept member warm runs on
/// ([`Members::start_warm`]).
pub(in crate::agents) struct Warming {
    /// Its agent.
    pub agent: KeptAgent,
    /// Stops the task, and the tick it runs: a resume, its letting go, or
    /// the hub's end fires it.
    pub stop: CancellationToken,
}

impl Kept {
    /// What its files on disk say of it, besides its history.
    pub(in crate::agents) fn meta(&self) -> Meta {
        Meta {
            depth: self.me.depth,
            description: self.description.clone(),
            subagent_type: self.subagent_type.clone(),
            omit_context: self.omit_context,
            cwd: self.cwd.clone(),
            model_spec: self.model_spec.clone(),
            last_turn: self.last_turn.clone(),
            reopened: self.reopened,
        }
    }
}

impl Members {
    /// The task that keeps `name` warm starts, under `hub_stop`: the one
    /// before it, if any, stops. None when it is not kept with its agent.
    pub(in crate::agents) fn start_warm(
        &mut self,
        name: &str,
        hub_stop: &CancellationToken,
    ) -> Option<Warming> {
        let kept = self.kept.iter_mut().find(|k| k.me.name == name)?;
        let agent = kept.agent.clone()?;
        kept.stop_tick();
        let stop = hub_stop.child_token();
        kept.tick = Some(stop.clone());
        Some(Warming { agent, stop })
    }

    /// `name`'s idle tick on `agent` ended, its cache refreshed at `warmed`
    /// (None: not refreshed), its history now `tokens` long. What its files
    /// say of it, while it is still kept on that agent; None once it is not
    /// (resumed, let go, pushed out of memory): what the tick did is then
    /// someone else's.
    pub(in crate::agents) fn ticked(
        &mut self,
        name: &str,
        agent: &KeptAgent,
        warmed: Option<Moment>,
        tokens: u64,
    ) -> Option<Meta> {
        let kept = self.kept.iter_mut().find(|k| k.me.name == name)?;
        if !kept.agent.as_ref().is_some_and(|a| Arc::ptr_eq(a, agent)) {
            return None;
        }
        if warmed.is_some() {
            kept.cache_used = warmed;
        }
        if tokens > 0 {
            kept.history_tokens = tokens;
        }
        Some(kept.meta())
    }

    /// The provider of `spec` refused a pre-warm at `effort`: what a
    /// refusal depends on (the model, and whether the effort puts it on a
    /// thinking budget). No member on both is pinged again in this
    /// conversation.
    pub(in crate::agents) fn takes_no_prewarm(&mut self, spec: &str, effort: Option<Effort>) {
        self.no_prewarm.insert((spec.to_string(), effort));
    }

    /// Whether the provider of `spec` refused a pre-warm at `effort`
    /// ([`takes_no_prewarm`](Self::takes_no_prewarm)).
    pub(in crate::agents) fn refused_prewarm(&self, spec: &str, effort: Option<Effort>) -> bool {
        self.no_prewarm.contains(&(spec.to_string(), effort))
    }
}
