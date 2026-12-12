//! T154: a kept member's prompt cache between turns, as main's own. Each of
//! its idle ticks is its own agent's [`Agent::cache_tick`] on the agent it
//! was kept with: the conversation's cache policy pings it (`keep_warm`,
//! within `keep_warm_time`) or compacts it (`compact_before_expire`), and
//! the spend goes on the conversation's ledger, as main's does. Each kept
//! member's ticks run on a task of their own ([`SubagentHub::keep_warm`]),
//! whatever main is doing: a member kept during main's turn is pinged during
//! that turn too, a host that holds its session (a line prompt waiting)
//! still has its members' caches kept, and one member's tick that hangs or
//! panics holds up no other's (T154 re-review NS3, NC5). A task ends when
//! its member is resumed or let go, when its ticks end (until its next
//! turn), and with the hub. A ping still out when its cache expires is cut
//! by the tick itself ([`Agent::cache_tick`]); a compaction runs to its end,
//! as main's does.

use std::{panic::AssertUnwindSafe, time::Duration};

use futures::FutureExt;
use haest_core::{
    __private::panic_message,
    Agent, ClockRef,
    cache::{
        CachePlan, CachePolicy, CachePolicyRef, CacheTick, IdleAction, IdleState, RequestShape,
        WarmCache, WarmError,
    },
};
use tokio::{runtime::Handle, time::sleep};
use tokio_util::sync::{CancellationToken, DropGuard};

use super::{SubagentHub, WeakHub};
use crate::agents::members::{KeptAgent, Moment, Warming};

/// What every kept member's warm task stops on: the hub's end. The tasks
/// hold the hub weakly, and only for the table and a compaction's write, so
/// a tick in flight never keeps a hub alive that its conversation dropped.
pub(super) struct Warmer {
    stop: CancellationToken,
    /// Fires `stop` when the hub drops.
    _dropped: DropGuard,
}

impl Default for Warmer {
    fn default() -> Self {
        let stop = CancellationToken::new();
        Self {
            _dropped: stop.clone().drop_guard(),
            stop,
        }
    }
}

impl SubagentHub {
    /// `name` was kept with its agent, or kept again: its idle ticks run on a
    /// task of its own from now on, inside a tokio runtime (none: no ticks),
    /// and the task before it stops. Each tick is its agent's
    /// [`Agent::cache_tick`] under the conversation's cache policy
    /// ([`SharedDeps::cache_policy`](haest_core::SharedDeps::cache_policy)):
    /// a ping's or a compaction's spend goes on the conversation's ledger,
    /// and what stops one is told to the human, naming the member. A ping
    /// that read or wrote the cache leaves it warm from when it was sent, so
    /// a member kept warm needs no `wake_up`. A compacted one's history on
    /// disk is the compacted one.
    pub(super) fn keep_warm(&self, name: &str) {
        let Ok(runtime) = Handle::try_current() else {
            return;
        };
        let Some(warming) = self.lock_members().start_warm(name, &self.0.warmer.stop) else {
            return;
        };
        drop(runtime.spawn(warm(self.downgrade(), name.to_string(), warming)));
    }
}

/// `name`'s idle ticks: sleeps until the next is due and runs it, until
/// `stop` or its ticks end.
async fn warm(hub: WeakHub, name: String, warming: Warming) {
    let Warming { agent, stop } = warming;
    let Some(clock) = set_up(&hub, &agent, &stop).await else {
        return;
    };
    loop {
        let Some(held) = stop.run_until_cancelled(agent.lock()).await else {
            return;
        };
        let Some(at) = held.next_cache_tick() else {
            return;
        };
        drop(held);
        let wait = Duration::from_millis(at.saturating_sub(clock.now_ms()));
        if stop.run_until_cancelled(sleep(wait)).await.is_none() {
            return;
        }
        let Some(mut held) = stop.run_until_cancelled(agent.lock()).await else {
            return;
        };
        if !tick(&hub, &name, &agent, &mut held, &stop).await {
            return;
        }
    }
}

/// Before the first tick: a member whose provider refused a pre-warm on
/// its model and effort is pinged no more (NS6). Its agent's clock; None
/// when `stop` fired or the hub is gone.
async fn set_up(hub: &WeakHub, agent: &KeptAgent, stop: &CancellationToken) -> Option<ClockRef> {
    let mut held = stop.run_until_cancelled(agent.lock()).await?;
    let refused = hub
        .upgrade()?
        .lock_members()
        .refused_prewarm(held.model_spec(), held.effort());
    if refused {
        let policy = held.cache_policy().clone();
        held.set_cache_policy(NoPing(policy));
    }
    Some(held.deps().shared().clock().clone())
}

/// One idle tick of `name` on `held` (its `agent`), and what it changed,
/// in the table and on disk. Whether its ticks go on: not after a panic in
/// it, which is logged naming the member, nor once the hub is gone.
async fn tick(
    hub: &WeakHub,
    name: &str,
    agent: &KeptAgent,
    held: &mut Agent,
    stop: &CancellationToken,
) -> bool {
    let sent = Moment::now(held.deps().shared().clock());
    let tick = match AssertUnwindSafe(held.cache_tick(stop)).catch_unwind().await {
        Ok(tick) => tick,
        Err(panic) => {
            let why = panic_message(panic.as_ref()).unwrap_or("a panic");
            let text = format!(
                "Keep-warm of agent \"{name}\" panicked: {why}; its prompt cache is kept warm no more."
            );
            held.deps().shared().services().debug(&text);
            return false;
        }
    };
    let warmed = matches!(&tick, CacheTick::Pinged(o) if o.cache != WarmCache::Uncached);
    let tokens = held.context_tokens();
    let Some(hub) = hub.upgrade() else {
        return false;
    };
    let meta = {
        let mut members = hub.lock_members();
        if matches!(tick, CacheTick::PingFailed(WarmError::Refused { .. })) {
            members.takes_no_prewarm(held.model_spec(), held.effort());
        }
        members.ticked(name, agent, warmed.then_some(sent), tokens)
    };
    // Written while the agent is held: a resume that took the member
    // meanwhile writes its own newer generation after this one.
    if let (Some(meta), CacheTick::Compacted(Some(_))) = (meta, &tick) {
        hub.persist(name, &meta, Some(held.history())).await;
    }
    true
}

/// A member's cache policy with its pings left out (T154 re-review NS6):
/// its provider refused a pre-warm, the human was told so once, and
/// compacting before its cache expires still goes on.
struct NoPing(CachePolicyRef);

#[warn(clippy::missing_trait_methods)]
impl CachePolicy for NoPing {
    fn plan(&self, request: &RequestShape<'_>) -> CachePlan {
        self.0.plan(request)
    }

    fn on_idle(&self, idle: &IdleState<'_>) -> IdleAction {
        match self.0.on_idle(idle) {
            IdleAction::Ping => IdleAction::Nothing,
            other => other,
        }
    }
}
