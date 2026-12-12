//! T154: the table's side of a kept member's idle ticks (hub/warm.rs): the
//! task that keeps one warm, what a tick changed, and the models whose
//! provider takes no pre-warm.

use std::sync::Arc;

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
    /// Its provider took no pre-warm before: no ping is sent.
    pub no_ping: bool,
}

impl Kept {
    /// When its agent's next idle tick is due, in its clock's milliseconds
    /// ([`Agent::next_cache_tick`](haest_core::Agent::next_cache_tick)); None
    /// when none is: its history is on disk only, its ticks ended, or a tick
    /// or a resume has its agent now.
    #[cfg(test)]
    fn next_tick(&self) -> Option<u64> {
        self.agent.as_ref()?.try_lock().ok()?.next_cache_tick()
    }

    /// What its files on disk say of it, besides its history.
    pub(in crate::agents) fn meta(&self) -> Meta {
        Meta {
            depth: self.me.depth,
            description: self.description.clone(),
            subagent_type: self.subagent_type.clone(),
            model_spec: self.model_spec.clone(),
            last_turn: self.last_turn.clone(),
            reopened: self.reopened,
        }
    }
}

impl Members {
    /// The earliest of the kept members' next idle ticks.
    #[cfg(test)]
    pub(in crate::agents) fn next_cache_tick(&self) -> Option<u64> {
        self.kept.iter().filter_map(Kept::next_tick).min()
    }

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
        let no_ping = self.no_prewarm.contains(&kept.model_spec);
        Some(Warming {
            agent,
            stop,
            no_ping,
        })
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

    /// `spec`'s provider refused a pre-warm: no member on it is pinged
    /// again in this conversation.
    pub(in crate::agents) fn takes_no_prewarm(&mut self, spec: &str) {
        self.no_prewarm.insert(spec.to_string());
    }
}
