//! T46, T144: a member whose turn ended however it ended (an answer, a
//! cap, an error, a stop), kept with its history while `subagent_resumes`
//! is above 0, so a message from main reopens it: a new turn on that
//! history. In this process only: a restart keeps none.

use std::mem;

use haest_core::{Message, ledger::Hold};

use super::{AgentError, AgentRef, Member, Members, SubagentCaps};

/// How many members are kept at once at most (D95): each holds its whole
/// history. One more pushes out the oldest, whose name stays taken. Every
/// member that ended is kept (T144), so this is a memory bound, not a
/// limit on what main may resume in an ordinary conversation.
pub(in crate::agents) const KEPT_MAX: usize = 32;

/// A member whose turn ended: what its next turn goes on from.
pub(in crate::agents) struct Kept {
    pub me: AgentRef,
    /// The Agent call's description.
    pub description: String,
    pub subagent_type: Option<String>,
    /// The model it ran on.
    pub model_spec: String,
    /// Its history as its last turn ended.
    pub history: Vec<Message>,
    /// How its last turn ended, as its next turn is told it.
    pub last_turn: String,
    /// How many times it was reopened before it stopped.
    pub reopened: u32,
    /// Messages that reached it while a reopen's start ran, which the host
    /// then refused: steered into the next reopen.
    pub pending: Vec<String>,
}

/// A member whose turn ended and whose keeping is not decided yet: its
/// card, and the messages that reached it meanwhile.
pub(in crate::agents) struct Closing {
    pub id: String,
    pub queue: Vec<String>,
}

impl Members {
    /// Keep `kept` (reopened fewer than `max` times), with what reached it
    /// as its turn ended: the oldest kept leaves when [`KEPT_MAX`] are
    /// (a message to it is then refused as let go). How many reopens it has
    /// left (0: not kept, it ran when the kept ones were let go).
    pub(in crate::agents) fn keep(&mut self, mut kept: Kept, max: u32) -> u32 {
        if self.let_go.contains(&kept.me.name) {
            return 0;
        }
        let left = max.saturating_sub(kept.reopened);
        if let Some(c) = self.closing.remove(&kept.me.name) {
            kept.pending.extend(c.queue);
        }
        self.kept.retain(|k| k.me.name != kept.me.name);
        if self.kept.len() >= KEPT_MAX {
            let gone = self.kept.remove(0);
            self.evicted.insert(gone.me.name);
        }
        self.kept.push(kept);
        left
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
    }

    /// The kept member `name` takes its seat again under its own name, at
    /// its depth, for a reopen sent by main (`from_main`; the person counts
    /// as main), with what `hold` holds of its budget; None when it is not
    /// kept. Decided under the table's one lock, so two reopens never race.
    /// Refused, and still kept, when it was reopened as often as one may be,
    /// when the sender is a peer (told to ask main), when `max_concurrent`
    /// run, or when `hold` refuses. What reached it while kept waits for its
    /// agent.
    pub(in crate::agents) fn take_kept(
        &mut self,
        name: &str,
        caps: &SubagentCaps,
        run_id: &str,
        from_main: bool,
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
            return Err(AgentError::Refused(format!(
                "agent \"{name}\" has ended; only main can resume it: ask main (SendMessage to \"main\")"
            )));
        }
        let running = self.live.len();
        if running >= caps.max_concurrent {
            let max = caps.max_concurrent;
            return Err(AgentError::TooMany { running, max });
        }
        let held = hold()?;
        let mut kept = self.kept.remove(at);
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
