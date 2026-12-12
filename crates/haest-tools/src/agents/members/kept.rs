//! T46, T144: a member whose turn ended however it ended (an answer, a
//! cap, an error, a stop), kept with its history while `subagent_resumes`
//! is above 0, so a message from main reopens it: a new turn on that
//! history. In memory, and on disk too where the host keeps sidechains
//! (sidechain.rs): a restart then keeps them, and one pushed out of memory
//! by newer ones is read back when it is resumed.

use std::{mem, sync::Arc, time::Duration};

use haest_core::{Agent, ClockRef, Message, ledger::Hold};
use tokio::{sync::Mutex, time::Instant};
use tokio_util::sync::CancellationToken;

use super::{AgentError, AgentRef, Member, Members, SubagentCaps};

/// How many members are kept in memory at once at most (D95): each holds its
/// whole history. One more pushes out the oldest: one that is on disk stays
/// resumable (its history is read back), one that is not is let go, its name
/// still taken. Every member that ended is kept (T144), so this is a memory
/// bound, not a limit on what main may resume in an ordinary conversation.
pub(in crate::agents) const KEPT_MAX: usize = 32;

/// How much sooner than its cache's lifetime a member's cache counts as
/// cold when `subagent_wake_minutes` is unset (T154): a resume sent just
/// before the cache expires may reach the provider just after.
const WAKE_MARGIN: Duration = Duration::from_secs(30);

/// A kept member's agent, its history and its prompt cache's state with it
/// (T154): what a resume goes on from, and what an idle tick refreshes
/// ([`Agent::cache_tick`]). Shared (`Arc`) by the hub's table and a tick that
/// runs outside the table's lock; a tokio `Mutex` held across the tick's
/// model call, so one tick or one resume has it at a time: single-flight is
/// the point (RS-INT-5).
pub(in crate::agents) type KeptAgent = Arc<Mutex<Agent>>;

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

/// A member whose turn ended: what its next turn goes on from.
pub(in crate::agents) struct Kept {
    pub me: AgentRef,
    /// The Agent call's description.
    pub description: String,
    pub subagent_type: Option<String>,
    /// The model it ran on.
    pub model_spec: String,
    /// Its agent as its last turn ended; None while only its card is in
    /// memory and the history is on disk, read when it is resumed (such a
    /// card does not count toward [`KEPT_MAX`]).
    pub agent: Option<KeptAgent>,
    /// Its history is on disk: it may leave memory, and a restart keeps it.
    /// Always true for a card with no history here.
    pub persisted: bool,
    /// How its last turn ended, as its next turn is told it.
    pub last_turn: String,
    /// When its turn ended: where its idle time starts (T148). None for one
    /// a restart brought back, whose idle time nobody knows: it counts as
    /// cold.
    pub ended: Option<Moment>,
    /// When its prompt cache was last refreshed: as its turn ended, then
    /// at each keep-warm ping (T154). None as `ended` is.
    pub cache_used: Option<Moment>,
    /// What its prompt cache holds of its history.
    pub cache: HistoryCache,
    /// How many tokens its last model call read: what a resume reads again.
    /// 0 = not known (a restart brought it back).
    pub history_tokens: u64,
    /// How many times it was reopened before it stopped.
    pub reopened: u32,
    /// Messages that reached it while a reopen's start ran, which the host
    /// then refused: steered into the next reopen.
    pub pending: Vec<String>,
    /// Stops the idle tick running on its agent now, if one is: a resume
    /// that takes the agent does not wait for a ping (T154).
    pub tick: Option<CancellationToken>,
}

impl Kept {
    /// Its history here, or None when it is on disk only.
    pub(in crate::agents) async fn history(&self) -> Option<Vec<Message>> {
        let agent = self.agent.as_ref()?;
        Some(agent.lock().await.history().to_vec())
    }
}

impl Members {
    /// Whether `name`'s turn may be kept: it did not run when the kept ones
    /// were let go.
    pub(in crate::agents) fn keeps(&self, name: &str) -> bool {
        !self.let_go.contains(name)
    }

    /// Keep `kept` (reopened fewer than `max` times), with what reached it
    /// as its turn ended: when [`KEPT_MAX`] are in memory, the oldest of
    /// them leaves it (to disk, when it is there; else a message to it is
    /// refused as let go). How many reopens it has left (0: not kept, it
    /// ran when the kept ones were let go).
    pub(in crate::agents) fn keep(&mut self, mut kept: Kept, max: u32) -> u32 {
        if self.let_go.contains(&kept.me.name) {
            return 0;
        }
        let left = max.saturating_sub(kept.reopened);
        kept.pending.extend(self.take_queue(&kept.me.name));
        self.kept.retain(|k| k.me.name != kept.me.name);
        let loaded = self.kept.iter().filter(|k| k.agent.is_some()).count();
        if kept.agent.is_some() && loaded >= KEPT_MAX {
            let at = self.kept.iter().position(|k| k.agent.is_some());
            if let Some(at) = at {
                // Out of memory, out of its idle ticks too (T154).
                if self.kept[at].persisted {
                    self.kept[at].agent = None;
                } else {
                    let gone = self.kept.remove(at);
                    self.evicted.insert(gone.me.name);
                }
            }
        }
        self.kept.push(kept);
        left
    }

    /// A member a restart brought back from disk, its history not read: kept
    /// as one that ended is, unless it is running, kept already, or was
    /// reopened as often as one may be (then a message to it says so). Its
    /// name is taken. `kept` is a card: no history, on disk. Whether it is
    /// kept.
    pub(in crate::agents) fn restore_kept(&mut self, kept: Kept, max: u32) -> bool {
        let name = kept.me.name.clone();
        if self.live.iter().any(|m| m.me.name == name)
            || self.kept.iter().any(|k| k.me.name == name)
        {
            return false;
        }
        self.finished.insert(name.clone());
        if kept.reopened >= max {
            self.used_up.insert(name);
            return false;
        }
        self.kept.push(kept);
        true
    }

    /// How many times `name` was reopened, when it is kept.
    pub(in crate::agents) fn reopened_of(&self, name: &str) -> Option<u32> {
        let k = self.kept.iter().find(|k| k.me.name == name)?;
        Some(k.reopened)
    }

    /// `name` ended again, reopened as often as one may be: a message to it
    /// says so.
    pub(in crate::agents) fn use_up(&mut self, name: &str) {
        self.used_up.insert(name.to_string());
    }

    /// Every kept member leaves (a fresh conversation), and none running
    /// now (a reopen too) is kept when its turn ends later; a spawn
    /// whose start is refused (it never ran) instead frees its name for a
    /// fresh member, which is kept as any is ([`forget`](Members::forget)).
    pub(in crate::agents) fn clear_kept(&mut self) {
        self.kept.clear();
        self.evicted.clear();
        let running = self.live.iter().map(|m| m.me.name.clone());
        self.let_go.extend(running);
        // One whose turn just ended, its keeping not decided, belongs to the
        // conversation that is gone too.
        self.let_go.extend(self.closing.keys().cloned());
    }

    /// The kept member `name` takes its seat again under its own name, at
    /// its depth, for a reopen sent by main (`from_main`; the person counts
    /// as main), with what `hold` holds of its budget; None when it is not
    /// kept. Decided under the table's one lock, so two reopens never race.
    /// `unwoken` is the moment now when the message does not say it wakes the
    /// member up (SendMessage's `wake_up`), else None. Refused, and still
    /// kept, when it was reopened as often as one may be, when the sender is
    /// a peer (told to ask main), when the member idled past
    /// [`SubagentCaps::wake_after`] and `unwoken` is set (T148),
    /// when `max_concurrent` run, or when `hold` refuses. What reached it while kept waits for its
    /// agent.
    pub(in crate::agents) fn take_kept(
        &mut self,
        name: &str,
        caps: &SubagentCaps,
        run_id: &str,
        from_main: bool,
        unwoken: Option<Moment>,
        hold: impl FnOnce() -> Result<Option<Hold>, AgentError>,
    ) -> Result<Option<Reseated<'_>>, AgentError> {
        if self.used_up.contains(name) {
            let (name, resumes) = (name.to_string(), caps.resumes);
            return Err(AgentError::ResumesUsedUp { name, resumes });
        }
        if self.evicted.contains(name) {
            let name = name.to_string();
            return Err(AgentError::LetGo {
                name,
                max: KEPT_MAX,
            });
        }
        let Some(at) = self.kept.iter().position(|k| k.me.name == name) else {
            return Ok(None);
        };
        if !from_main {
            return Err(only_main(name));
        }
        if let Some(now) = unwoken {
            self.kept[at].must_be_woken(now, caps.wake_after)?;
        }
        let running = self.live.len();
        if running >= caps.max_concurrent {
            let max = caps.max_concurrent;
            return Err(AgentError::TooMany { running, max });
        }
        let held = hold()?;
        let mut kept = self.kept.remove(at);
        // Its resume takes its agent: a ping on it now stops (T154).
        if let Some(tick) = kept.tick.take() {
            tick.cancel();
        }
        let seat = self.live.len();
        self.seat(name.to_string(), kept.me.depth, run_id);
        let m = &mut self.live[seat];
        m.ran_before = true;
        m.pending = mem::take(&mut kept.pending);
        let member = &self.live[seat];
        Ok(Some(Reseated { member, kept, held }))
    }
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

    /// How long since `earlier`: the longer of what each clock says, so a
    /// sleep that stopped the monotonic clock still counts, and a wall clock
    /// set back never shortens it.
    fn since(self, earlier: Self) -> Duration {
        let wall = Duration::from_millis(self.wall_ms.saturating_sub(earlier.wall_ms));
        self.mono.saturating_duration_since(earlier.mono).max(wall)
    }
}

impl Kept {
    /// Refuses a resume at `now` that does not say it wakes this member up
    /// (T148), when its prompt cache is cold: unused for longer than the
    /// setting's `after` or, with it unset, than its cache's lifetime less
    /// [`WAKE_MARGIN`] (T154), or for as long as nobody knows. Never when
    /// its cache holds nothing of its history (whatever the setting: there
    /// is nothing to lose), nor when `after` is 0.
    fn must_be_woken(&self, now: Moment, after: Option<Duration>) -> Result<(), AgentError> {
        let after = match (self.cache, after) {
            (HistoryCache::Nothing, _) => return Ok(()),
            (_, Some(after)) if after.is_zero() => return Ok(()),
            (_, Some(after)) => Some(after),
            (HistoryCache::For(life), None) => Some(life.saturating_sub(WAKE_MARGIN)),
            (HistoryCache::Unknown, None) => None,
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

/// A kept member seated again ([`Members::take_kept`]): its seat, what it
/// was kept with, and the USD its budget holds.
pub(in crate::agents) struct Reseated<'a> {
    pub member: &'a Member,
    pub kept: Kept,
    pub held: Option<Hold>,
}

/// A peer's message to a member that ended: only main resumes one (D95).
pub(super) fn only_main(name: &str) -> AgentError {
    AgentError::Refused(format!(
        "agent \"{name}\" has ended; only main can resume it: ask main (SendMessage to \"main\")"
    ))
}
