//! T148, T154: whether a kept member's prompt cache is still warm, so a
//! resume that does not say it wakes the member up may go on: the moments a
//! member's idle time is told by, what its cache holds of its history, and
//! the check itself.

use std::time::Duration;

use haest_core::{ClockRef, caps::WakeAfter};
use tokio::time::Instant;

use super::{AgentError, Kept};

/// How much sooner than its cache's lifetime a member's cache counts as
/// cold under [`WakeAfter::FollowsCache`] (T154): a resume sent just before
/// the cache expires may reach the provider just after.
pub(in crate::agents) const WAKE_MARGIN: Duration = Duration::from_secs(30);

/// What a member's prompt cache holds of its history (T148, T154): what
/// decides whether a resume must say it wakes the member up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::agents) enum HistoryCache {
    /// Nothing to lose: its model's price gives a cache read no discount, or
    /// its last model call cached no history (or it made none).
    Nothing,
    /// Its history, from each request that used it, for this long.
    For(Duration),
    /// Not known: a restart brought it back, its plan with nothing of it.
    Unknown,
}

/// A moment on both clocks a member's idle time is told by (RS-INT-14): the
/// monotonic one, which stops while a laptop sleeps, and the host's wall
/// clock ([`Clock`](haest_core::Clock)), which does not.
#[derive(Debug, Clone, Copy)]
pub(in crate::agents) struct Moment {
    mono: Instant,
    wall_ms: u64,
}

impl Moment {
    /// Now, on `clock` and on the monotonic clock.
    pub(in crate::agents) fn now(clock: &ClockRef) -> Self {
        Self {
            mono: Instant::now(),
            wall_ms: clock.now_ms(),
        }
    }

    /// The moment `clock` read `wall_ms`, at or before now: as long before
    /// now on the monotonic clock as on `clock`. For a moment the host's
    /// code knows only on its clock (a model call's start, T154 re-review
    /// NS2), a short span ago: a sleep inside it ages the moment on both
    /// clocks, which only makes it older. A wall clock stepped back inside
    /// it errs warm, by at most that span (the moment is then now).
    pub(in crate::agents) fn at(clock: &ClockRef, wall_ms: u64) -> Self {
        let now = Self::now(clock);
        let ago = Duration::from_millis(now.wall_ms.saturating_sub(wall_ms));
        Self {
            mono: now.mono.checked_sub(ago).unwrap_or(now.mono),
            wall_ms: wall_ms.min(now.wall_ms),
        }
    }

    /// How long since `earlier`: the longer of what each clock says, so a
    /// sleep that stopped the monotonic clock still counts, and a wall clock
    /// set back never shortens it.
    pub(in crate::agents) fn since(self, earlier: Self) -> Duration {
        let wall = Duration::from_millis(self.wall_ms.saturating_sub(earlier.wall_ms));
        self.mono.saturating_duration_since(earlier.mono).max(wall)
    }
}

impl Kept {
    /// Refuses a resume at `now` that does not say it wakes this member up
    /// (T148), when its prompt cache is cold: unused for longer than
    /// `after` says ([`WakeAfter::After`]; its cache's lifetime less
    /// [`WAKE_MARGIN`] under [`WakeAfter::FollowsCache`], T154), or for as
    /// long as nobody knows. Never when its cache holds nothing of its
    /// history (whatever the setting: there is nothing to lose), nor under
    /// [`WakeAfter::Never`].
    pub(super) fn must_be_woken(&self, now: Moment, after: WakeAfter) -> Result<(), AgentError> {
        if !after.checks() {
            return Ok(());
        }
        let after = match (self.cache, after) {
            (HistoryCache::Nothing, _) => return Ok(()),
            (_, WakeAfter::After(after)) => Some(after),
            (HistoryCache::For(life), _) => Some(life.saturating_sub(WAKE_MARGIN)),
            (HistoryCache::Unknown, _) => None,
        };
        // A cache kept warm since its turn ended is as hot as its last ping.
        let unused = self.cache_used.map(|at| now.since(at));
        if unused
            .zip(after)
            .is_some_and(|(unused, after)| unused <= after)
        {
            return Ok(());
        }
        let idle = self.ended.map(|at| now.since(at));
        Err(AgentError::NeedsWakeUp {
            name: self.me.name.clone(),
            idle,
            tokens: Some(self.history_tokens).filter(|t| *t > 0),
        })
    }
}
