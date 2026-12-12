//! The idle conversation's prompt caches (feature `session`): main's, and
//! since T154 each kept subagent's, on the one tick the session's driver
//! runs between turns.

use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::{Runtime, Ui};

impl<U: Ui + 'static> Runtime<U> {
    /// How long until the next idle tick: main's
    /// ([`Agent::next_cache_tick`](haest_core::Agent::next_cache_tick)) or a
    /// kept subagent's ([`SubagentHub::next_cache_tick`](haest_tools::SubagentHub::next_cache_tick)),
    /// whichever comes first.
    pub(crate) fn next_cache_tick(&self) -> Option<Duration> {
        let main = self.agent().next_cache_tick();
        let at = main
            .into_iter()
            .chain(self.subagents.next_cache_tick())
            .min()?;
        let now = self.agent().deps().shared().clock().now_ms();
        Some(Duration::from_millis(at.saturating_sub(now)))
    }

    /// The tick that is due, as the `cache` setting says: main's
    /// ([`Agent::cache_tick`](haest_core::Agent::cache_tick)), then the kept
    /// subagents' ([`SubagentHub::cache_tick`](haest_tools::SubagentHub::cache_tick));
    /// a compaction of main is in the session file once it returns. The
    /// earliest of them counts as due, as the driver woke for it.
    pub(crate) async fn cache_tick(&mut self, cancel: &CancellationToken) {
        let main = self.agent().next_cache_tick();
        let subagents = self.subagents.next_cache_tick();
        let now = self.agent().deps().shared().clock().now_ms();
        let Some(due) = main.into_iter().chain(subagents).min() else {
            return;
        };
        let due = due.max(now);
        if main.is_some_and(|at| at <= due) {
            self.agent.cache_tick(cancel).await;
            self.hooks.flush().await;
        }
        if subagents.is_some_and(|at| at <= due) && !cancel.is_cancelled() {
            self.subagents.cache_tick(cancel).await;
        }
    }
}
