//! T46, T144: a member whose turn ended however it ended (an answer, a
//! cap, an error, a stop), kept with its history while `subagent_resumes`
//! is above 0, so a message from main reopens it: a new turn on that
//! history. In memory, and on disk too where the host keeps sidechains
//! (sidechain.rs): a restart then keeps them, and one pushed out of memory
//! by newer ones is read back when it is resumed.

use std::{mem, path::PathBuf, sync::Arc};

use haest_core::{Agent, Message, ledger::Hold};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use super::{AgentError, AgentRef, HistoryCache, Member, Members, Moment, SubagentCaps};

/// How many members are kept in memory at once at most (D95): each holds its
/// whole history. One more pushes out the oldest: one that is on disk stays
/// resumable (its history is read back), one that is not is let go, its name
/// still taken. Every member that ended is kept (T144), so this is a memory
/// bound, not a limit on what main may resume in an ordinary conversation.
pub(in crate::agents) const KEPT_MAX: usize = 32;

/// A kept member's agent, its history and its prompt cache's state with it
/// (T154): what a resume goes on from, and what an idle tick refreshes
/// ([`Agent::cache_tick`]). Shared (`Arc`) by the hub's table and the task
/// that keeps it warm, outside the table's lock; a tokio `Mutex` held across the tick's
/// model call, so one tick or one resume has it at a time: single-flight is
/// the point (RS-INT-5). A tick holds it across its write of the history
/// it compacted too, on purpose: a resume that took the member meanwhile
/// waits, so its own later generation on disk is the newest.
pub(in crate::agents) type KeptAgent = Arc<Mutex<Agent>>;

/// A member whose turn ended: what its next turn goes on from.
pub(in crate::agents) struct Kept {
    pub me: AgentRef,
    /// The Agent call's description.
    pub description: String,
    pub subagent_type: Option<String>,
    /// Its system prompt leaves out the instruction files (T157).
    pub omit_context: bool,
    /// Where it worked, when not in the conversation's directory (T198).
    pub cwd: Option<PathBuf>,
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
    /// Stops the task that keeps it warm, and the tick that task runs now,
    /// if one does: a resume that takes the agent does not wait for a ping
    /// (T154).
    pub tick: Option<CancellationToken>,
}

impl Kept {
    /// Its history here, or None when it is on disk only.
    pub(in crate::agents) async fn history(&self) -> Option<Vec<Message>> {
        let agent = self.agent.as_ref()?;
        Some(agent.lock().await.history().to_vec())
    }

    /// The task that keeps it warm, if one does, stops, and so does the
    /// tick it runs (T154).
    pub(in crate::agents) fn stop_tick(&mut self) {
        if let Some(tick) = self.tick.take() {
            tick.cancel();
        }
    }

    /// Its agent is let go, and with it its idle ticks: the one running now
    /// stops (T154).
    fn drop_agent(&mut self) {
        self.stop_tick();
        self.agent = None;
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
        // One kept before under the name leaves, and its warm task with it.
        self.kept.retain_mut(|k| {
            let same = k.me.name == kept.me.name;
            if same {
                k.stop_tick();
            }
            !same
        });
        let loaded = self.kept.iter().filter(|k| k.agent.is_some()).count();
        if kept.agent.is_some() && loaded >= KEPT_MAX {
            let at = self.kept.iter().position(|k| k.agent.is_some());
            if let Some(at) = at {
                // Out of memory, out of its idle ticks too (T154).
                self.kept[at].drop_agent();
                if !self.kept[at].persisted {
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
        self.kept.iter_mut().for_each(Kept::drop_agent);
        self.kept.clear();
        self.evicted.clear();
        self.no_prewarm.clear();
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
    /// when `max_concurrent` run, or when `hold` refuses. What reached it
    /// while kept waits for its agent.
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
        kept.stop_tick();
        let seat = self.live.len();
        self.seat(name.to_string(), kept.me.depth, run_id);
        let m = &mut self.live[seat];
        m.ran_before = true;
        m.pending = mem::take(&mut kept.pending);
        let member = &self.live[seat];
        Ok(Some(Reseated { member, kept, held }))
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
