//! T154: a kept member's prompt cache between turns, as main's own. Each of
//! its idle ticks is its own agent's [`Agent::cache_tick`](haest_core::Agent::cache_tick)
//! on the agent it was kept with: the conversation's cache policy pings it
//! (`keep_warm`, within `keep_warm_time`) or compacts it
//! (`compact_before_expire`), and the spend goes on the conversation's
//! ledger, as main's does. The hub runs them on a timer task of its own
//! ([`Warmer`]), whatever main is doing: a member kept during main's turn
//! is pinged during that turn too, and a host that holds its session (a
//! line prompt waiting) still has its members' caches kept. They end when
//! the member is let go, and the task ends with the hub.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use haest_core::cache::{CacheTick, WarmCache};
use tokio::{runtime::Handle, sync::Notify, time::sleep};
use tokio_util::sync::{CancellationToken, DropGuard};

use super::{SubagentHub, WeakHub};
use crate::agents::members::Moment;

/// The hub's timer for its kept members' idle ticks: a task that sleeps
/// until the earliest is due and runs it, woken early when a member is kept
/// (its tick may come sooner). Started with the first member kept. It holds
/// the hub weakly, so the hub's last handle dropping ends it, and a tick in
/// flight then stops.
pub(super) struct Warmer {
    /// Wakes the task: a member was kept.
    wake: Arc<Notify>,
    /// The task was started.
    started: AtomicBool,
    /// What the task and its ticks stop on.
    stop: CancellationToken,
    /// Fires `stop` when the hub drops.
    _dropped: DropGuard,
}

impl Default for Warmer {
    fn default() -> Self {
        let stop = CancellationToken::new();
        Self {
            wake: Arc::default(),
            started: AtomicBool::new(false),
            _dropped: stop.clone().drop_guard(),
            stop,
        }
    }
}

impl SubagentHub {
    /// A member was kept with its agent, or kept again: its idle ticks are
    /// due from now on, so the timer wakes to see when the next one is. The
    /// first starts the timer, inside a tokio runtime (none: no ticks).
    pub(super) fn kept_with_agent(&self) {
        let warmer = &self.0.warmer;
        if !warmer.started.swap(true, Ordering::AcqRel) {
            let Ok(runtime) = Handle::try_current() else {
                warmer.started.store(false, Ordering::Release);
                return;
            };
            let task = warm(self.downgrade(), warmer.wake.clone(), warmer.stop.clone());
            drop(runtime.spawn(task));
        }
        warmer.wake.notify_one();
    }

    /// When the next idle tick of a kept member is due, in the
    /// conversation's clock's milliseconds
    /// ([`SharedDeps::clock`](haest_core::SharedDeps::clock)), as
    /// [`Agent::next_cache_tick`](haest_core::Agent::next_cache_tick) says
    /// for each: the earliest of them. None when none is due: none is kept
    /// with its agent, or the ticks of each have ended (until its next turn).
    pub(crate) fn next_cache_tick(&self) -> Option<u64> {
        self.lock_members().next_cache_tick()
    }

    /// One idle tick for each kept member whose tick is due (the earliest
    /// counts as due: the timer woke for it), on its own agent, as the
    /// conversation's cache policy says
    /// ([`SharedDeps::cache_policy`](haest_core::SharedDeps::cache_policy)).
    /// A ping's or a compaction's spend goes on the conversation's ledger,
    /// and what stops one is told to the human, naming the member. A ping
    /// that read or wrote the cache leaves it warm from when it was sent, so
    /// a member kept warm needs no `wake_up`. A compacted one's history on
    /// disk is the compacted one. `cancel` stops the tick, and so does a
    /// resume of the member it is on, or its letting go.
    pub(crate) async fn cache_tick(&self, cancel: &CancellationToken) {
        let clock = self.0.parent.deps().clock().clone();
        let (names, due) = self.lock_members().due_ticks(clock.now_ms());
        for name in names {
            if cancel.is_cancelled() {
                return;
            }
            let Some((agent, stop)) = self.lock_members().start_tick(&name, due, cancel) else {
                continue;
            };
            let mut held = agent.lock().await;
            let tick = if stop.is_cancelled() {
                CacheTick::Nothing
            } else {
                held.cache_tick(&stop).await
            };
            let warmed = match &tick {
                CacheTick::Pinged(o) if o.cache != WarmCache::Uncached => {
                    Some(Moment::at(held.deps().shared().clock(), o.sent_at_ms))
                }
                _ => None,
            };
            let tokens = held.context_tokens();
            let meta = self.lock_members().ticked(&name, &agent, warmed, tokens);
            // Written while the agent is held: a resume that took the member
            // meanwhile writes its own newer generation after this one.
            if let (Some(meta), CacheTick::Compacted(Some(_))) = (meta, &tick) {
                self.persist(&name, &meta, Some(held.history())).await;
            }
        }
    }
}

/// The timer: sleeps until the earliest kept member's tick is due, or a
/// member is kept, or the hub is gone (`stop`), and runs what is due.
async fn warm(hub: WeakHub, wake: Arc<Notify>, stop: CancellationToken) {
    loop {
        let wait = {
            let Some(hub) = hub.upgrade() else { return };
            let now = hub.0.parent.deps().clock().now_ms();
            let next = hub.next_cache_tick();
            next.map(|at| std::time::Duration::from_millis(at.saturating_sub(now)))
        };
        tokio::select! {
            () = stop.cancelled() => return,
            () = wake.notified() => continue,
            () = sleep(wait.unwrap_or_default()), if wait.is_some() => {}
        }
        let Some(hub) = hub.upgrade() else { return };
        hub.cache_tick(&stop).await;
    }
}
