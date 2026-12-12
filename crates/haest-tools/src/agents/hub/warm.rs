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
//! turn), and with the hub.

use std::{any::Any, panic::AssertUnwindSafe, time::Duration};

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
use crate::agents::members::{Moment, Warming};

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

    /// When the next idle tick of a kept member is due, in the
    /// conversation's clock's milliseconds: the earliest of them. None when
    /// none is due.
    #[cfg(test)]
    pub(crate) fn next_cache_tick(&self) -> Option<u64> {
        self.lock_members().next_cache_tick()
    }
}

/// `name`'s idle ticks: sleeps until the next is due and runs it, until
/// `stop` or its ticks end. A panic in a tick is logged, naming the member,
/// and ends its ticks.
async fn warm(hub: WeakHub, name: String, warming: Warming) {
    let Warming {
        agent,
        stop,
        no_ping,
    } = warming;
    let Some(mut held) = stop.run_until_cancelled(agent.lock()).await else {
        return;
    };
    if no_ping {
        let policy = held.cache_policy().clone();
        held.set_cache_policy(NoPing(policy));
    }
    let clock = held.deps().shared().clock().clone();
    drop(held);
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
        let sent = Moment::now(&clock);
        let tick = match until_expiry(&mut held, &stop, &clock).await {
            Ok(tick) => tick,
            Err(panic) => {
                let why = panic_message(panic.as_ref()).unwrap_or("a panic");
                let text = format!(
                    "Keep-warm of agent \"{name}\" panicked: {why}; its prompt cache is kept warm no more."
                );
                held.deps().shared().services().debug(&text);
                return;
            }
        };
        let warmed = matches!(&tick, CacheTick::Pinged(o) if o.cache != WarmCache::Uncached);
        let tokens = held.context_tokens();
        let Some(hub) = hub.upgrade() else {
            return;
        };
        let meta = {
            let mut members = hub.lock_members();
            if matches!(tick, CacheTick::PingFailed(WarmError::Refused { .. })) {
                members.takes_no_prewarm(held.model_spec());
            }
            members.ticked(&name, &agent, warmed.then_some(sent), tokens)
        };
        // Written while the agent is held: a resume that took the member
        // meanwhile writes its own newer generation after this one.
        if let (Some(meta), CacheTick::Compacted(Some(_))) = (meta, &tick) {
            hub.persist(&name, &meta, Some(held.history())).await;
        }
    }
}

/// `held`'s idle tick, stopped by `stop` and cut when its prompt cache
/// expires: a ping that hangs (a half-open connection) holds the member no
/// longer than its cache would have lived (RS-INT-12). A panic in it comes
/// back as its payload.
async fn until_expiry(
    held: &mut Agent,
    stop: &CancellationToken,
    clock: &ClockRef,
) -> Result<CacheTick, Box<dyn Any + Send>> {
    let left = expires_ms(held).map(|at| Duration::from_millis(at.saturating_sub(clock.now_ms())));
    let cut = stop.child_token();
    let tick = AssertUnwindSafe(held.cache_tick(&cut)).catch_unwind();
    tokio::pin!(tick);
    tokio::select! {
        tick = &mut tick => tick,
        () = sleep(left.unwrap_or_default()), if left.is_some() => {
            cut.cancel();
            tick.await
        }
    }
}

/// When `agent`'s prompt cache expires, in its clock's milliseconds: its
/// last refresh, plus the lifetime its last request cached for.
fn expires_ms(agent: &Agent) -> Option<u64> {
    let life = agent.last_cache_plan()?.last_ttl()?.lifetime();
    let life = u64::try_from(life.as_millis()).unwrap_or(u64::MAX);
    Some(agent.cache_refreshed_ms()?.saturating_add(life))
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
