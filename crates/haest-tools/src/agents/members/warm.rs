//! T154: the table's side of a kept member's idle ticks (hub/warm.rs): which
//! are due, the tick a resume stops, and what a tick changed.

use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::{Kept, KeptAgent, Members, Moment};
use crate::agents::sidechain::Meta;

impl Kept {
    /// When its agent's next idle tick is due, in its clock's milliseconds
    /// ([`Agent::next_cache_tick`](haest_core::Agent::next_cache_tick)); None
    /// when none is: its history is on disk only, its ticks ended, or a tick
    /// or a resume has its agent now.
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
    pub(in crate::agents) fn next_cache_tick(&self) -> Option<u64> {
        self.kept.iter().filter_map(Kept::next_tick).min()
    }

    /// The kept members whose idle tick is due at `now`, and the time due
    /// is up to: each one's that has come, or else the earliest (the one a
    /// caller woke for, on a clock that has not quite reached it).
    pub(in crate::agents) fn due_ticks(&self, now: u64) -> (Vec<String>, u64) {
        let Some(earliest) = self.next_cache_tick() else {
            return (Vec::new(), now);
        };
        let due = now.max(earliest);
        let names = self
            .kept
            .iter()
            .filter(|k| k.next_tick().is_some_and(|at| at <= due));
        (names.map(|k| k.me.name.clone()).collect(), due)
    }

    /// `name`'s idle tick starts, while it is still due by `due`: its agent,
    /// and the token that stops it, which a resume fires
    /// ([`take_kept`](Members::take_kept)) and so does `cancel`. None when it
    /// is no longer kept here, its tick is no longer due (a turn ran it
    /// meanwhile), or one is running on it already.
    pub(in crate::agents) fn start_tick(
        &mut self,
        name: &str,
        due: u64,
        cancel: &CancellationToken,
    ) -> Option<(KeptAgent, CancellationToken)> {
        let kept = self.kept.iter_mut().find(|k| k.me.name == name)?;
        if kept.tick.is_some() || !kept.next_tick().is_some_and(|at| at <= due) {
            return None;
        }
        let agent = kept.agent.clone()?;
        let token = cancel.child_token();
        kept.tick = Some(token.clone());
        Some((agent, token))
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
        kept.tick = None;
        if warmed.is_some() {
            kept.cache_used = warmed;
        }
        if tokens > 0 {
            kept.history_tokens = tokens;
        }
        Some(kept.meta())
    }
}
