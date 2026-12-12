//! T154: a kept member's prompt cache between turns, as main's own. Each of
//! its idle ticks is its own agent's [`Agent::cache_tick`](haest_core::Agent::cache_tick)
//! on the agent it was kept with: the conversation's cache policy pings it
//! (`keep_warm`, within `keep_warm_time`) or compacts it
//! (`compact_before_expire`), and the spend goes on the conversation's
//! ledger, as main's does. Whoever drives main's ticks drives these
//! (haest-runtime's session); they end when the member is let go.

use haest_core::cache::CacheTick;
use tokio_util::sync::CancellationToken;

use super::SubagentHub;
use crate::agents::members::Moment;

impl SubagentHub {
    /// When the next idle tick of a subagent that ended and is kept to be
    /// resumed is due, in the conversation's clock's milliseconds
    /// ([`SharedDeps::clock`](haest_core::SharedDeps::clock)), as
    /// [`Agent::next_cache_tick`](haest_core::Agent::next_cache_tick) says
    /// for main: the earliest of them. None when none is due: none is kept
    /// with its history in memory, or the ticks of each have ended (until
    /// its next turn). A host that keeps main's cache warm sleeps until the
    /// earlier of the two and calls [`cache_tick`](Self::cache_tick) when
    /// this one is due.
    pub fn next_cache_tick(&self) -> Option<u64> {
        self.lock_members().next_cache_tick()
    }

    /// One idle tick for each kept subagent whose tick is due (the earliest
    /// counts as due: call it at [`next_cache_tick`](Self::next_cache_tick)),
    /// between main's turns: what [`Agent::cache_tick`](haest_core::Agent::cache_tick)
    /// does for main, on the subagent's own agent and as the conversation's
    /// cache policy says ([`SharedDeps::cache_policy`](haest_core::SharedDeps::cache_policy)).
    /// A ping's or a compaction's spend goes on the conversation's ledger,
    /// and what stops one is told to the human, as main's are. A subagent
    /// kept warm stays hot: a resume does not need `wake_up` while a ping
    /// keeps its cache alive ([`SubagentCaps::wake_after`](haest_core::caps::SubagentCaps::wake_after)).
    /// A compacted one's history on disk is the compacted one. `cancel` stops
    /// the tick, and so does a resume of the subagent it is on. One let go
    /// ([`clear_kept`](Self::clear_kept), resumed as often as one may be,
    /// pushed out of memory by newer ones) has no ticks.
    pub async fn cache_tick(&self, cancel: &CancellationToken) {
        let clock = self.0.parent.deps().clock().clone();
        let due = self.lock_members().due_ticks(clock.now_ms());
        for name in due {
            if cancel.is_cancelled() {
                return;
            }
            let Some((agent, stop)) = self.lock_members().start_tick(&name, cancel) else {
                continue;
            };
            let mut held = agent.lock().await;
            let tick = if stop.is_cancelled() {
                CacheTick::Nothing
            } else {
                held.cache_tick(&stop).await
            };
            // A ping that read the cache or wrote it leaves it warm from now.
            let warmed = matches!(tick, CacheTick::Pinged(_)).then(|| Moment::now(&clock));
            let tokens = held.context_tokens();
            let meta = self.lock_members().ticked(&name, &agent, warmed, tokens);
            if let (Some(meta), CacheTick::Compacted(Some(_))) = (meta, &tick) {
                self.persist(&name, &meta, Some(held.history())).await;
            }
        }
    }
}
