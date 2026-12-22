//! The hub's table: every agent whose turn has not ended, and every name ever
//! used. A finished agent leaves; only its name stays, and while
//! `subagent_resumes` is above 0 its history too, to be reopened from
//! (kept.rs).

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use haest_core::{AgentControl, now_ms, provider::Effort};
use tokio_util::sync::CancellationToken;

use super::{AgentError, AgentRef, MAIN_AGENT, SpawnInput, SubagentCaps};

mod closing;
mod durable;
mod kept;
mod wake;
mod warm;

use closing::Closing;
pub(super) use closing::Released;
use durable::Owed;
#[cfg(test)]
pub(super) use kept::KEPT_MAX;
pub(super) use kept::{Kept, KeptAgent, Reseated};
pub(super) use wake::{HistoryCache, Moment, WAKE_MARGIN};
pub(super) use warm::Warming;

/// Unique per hub, so the same agent name in a revived host is a different id.
pub(super) fn run_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    format!("{:x}{:x}", now_ms(), SEQ.fetch_add(1, Ordering::Relaxed))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Running,
    Done,
    Stopped,
    /// Suspended to go on later ([`SubagentHub::suspend_all`](super::SubagentHub::suspend_all)).
    Suspended,
}

pub(super) struct Member {
    pub me: AgentRef,
    pub id: String,
    pub status: Status,
    /// Stops its turn (StopAgent).
    pub stop: CancellationToken,
    /// Suspends its turn, to go on later.
    pub suspend: CancellationToken,
    /// None until its agent is built.
    control: Option<AgentControl>,
    /// Messages that arrived before its agent existed: steered in once it does.
    pending: Vec<String>,
    /// Its turn is a durable run: suspended, it goes on later.
    pub durable: bool,
    /// Where it works, when not in the conversation's directory.
    pub cwd: Option<PathBuf>,
    /// It ran before (a restart, or the turn it is resumed from): refused
    /// now, its name stays taken.
    ran_before: bool,
}

impl Member {
    pub(super) fn steer(&mut self, text: String) {
        match &self.control {
            Some(c) => {
                c.steer(text);
            }
            None => self.pending.push(text),
        }
    }

    pub(super) fn abort(&self) {
        self.stop.cancel();
        if let Some(c) = &self.control {
            c.abort();
        }
    }

    /// StopAgent: a running member's turn stops; false when it is not
    /// running.
    pub(super) fn stop(&mut self) -> bool {
        if self.status != Status::Running {
            return false;
        }
        self.status = Status::Stopped;
        self.abort();
        true
    }

    /// Its turn stops to go on later: its driver suspends it.
    pub(super) fn suspend(&mut self) {
        self.status = Status::Suspended;
        self.suspend.cancel();
    }
}

/// An agent's address from free text: at most 24 characters.
fn slug(text: &str) -> String {
    haest_core::tool::slug(text, 24, "agent")
}

#[derive(Default)]
pub(super) struct Members {
    live: Vec<Member>,
    finished: HashSet<String>,
    seq: u64,
    /// Durable background members' answers not taken in yet.
    owed: Vec<Owed>,
    /// Members a resume takes on, or whose call goes on with them: an
    /// answer for one that is not back yet waits for it (`held`).
    awaited: HashSet<String>,
    /// Answers held for a starter that is not back yet: (starter, answer).
    held: Vec<(String, String)>,
    /// Members whose turn ended, kept to be reopened, oldest first.
    kept: Vec<Kept>,
    /// Members reopened as many times as one may be, ended again.
    used_up: HashSet<String>,
    /// Members kept, then pushed out by newer ones ([`KEPT_MAX`](kept::KEPT_MAX)): their
    /// histories are gone.
    evicted: HashSet<String>,
    /// Members whose turn ended and whose keeping is not decided yet
    /// (between [`leave`](Members::leave) and `keep`): a message that
    /// reaches one waits here, and is read by its next turn if it is kept.
    closing: HashMap<String, Closing>,
    /// Members running when the kept ones were let go (`clear_kept`): never
    /// kept after. A name is one member while it stays taken; a spawn whose
    /// start was refused (it never ran) frees its name and leaves this set
    /// (`forget`).
    let_go: HashSet<String>,
    /// The model specs, each at an effort, whose provider refused a
    /// pre-warm (T154 re-review NS6, review 3 RC3): no member on one is
    /// pinged again in this conversation, so the human is not told again.
    no_prewarm: HashSet<(String, Option<Effort>)>,
}

impl Members {
    pub(super) fn running(&self) -> impl Iterator<Item = &Member> {
        self.live.iter().filter(|m| m.status == Status::Running)
    }

    /// Every member whose turn has not ended (running, or stopping).
    pub(super) fn live_mut(&mut self) -> impl Iterator<Item = &mut Member> {
        self.live.iter_mut()
    }

    pub(super) fn get_mut(&mut self, name: &str) -> Option<&mut Member> {
        self.live.iter_mut().find(|m| m.me.name == name)
    }

    /// Where the running member `name` works, when not in the
    /// conversation's directory.
    pub(super) fn cwd_of(&self, name: &str) -> Option<PathBuf> {
        let m = self.live.iter().find(|m| m.me.name == name)?;
        m.cwd.clone()
    }

    /// Ever started here (running, or finished and gone).
    pub(super) fn known(&self, name: &str) -> bool {
        self.finished.contains(name) || self.live.iter().any(|m| m.me.name == name)
    }

    /// Who a message can reach right now, for a refusal.
    pub(super) fn reachable(&self) -> Vec<String> {
        let mut names = vec![MAIN_AGENT.to_string()];
        names.extend(self.running().map(|m| m.me.name.clone()));
        names
    }

    /// Check the caps and take a unique name for a new agent of `from`.
    pub(super) fn reserve(
        &mut self,
        from: &AgentRef,
        input: &SpawnInput,
        caps: &SubagentCaps,
        run_id: &str,
    ) -> Result<&Member, AgentError> {
        if from.depth >= caps.max_depth {
            return Err(AgentError::TooDeep {
                max_depth: caps.max_depth,
            });
        }
        // Every member whose turn has not ended runs: one StopAgent stopped
        // too, until its turn ends (a tool that ignores its cancel).
        let running = self.live.len();
        if running >= caps.max_concurrent {
            return Err(AgentError::TooMany {
                running,
                max: caps.max_concurrent,
            });
        }
        self.seq += 1;
        let seq = self.seq;
        let mut name = match &input.name {
            Some(n) => slug(n),
            None => format!("{}-{seq}", slug(&input.description)),
        };
        if name == MAIN_AGENT || self.known(&name) {
            // `{name}-{seq}` may be taken too (an agent asked to be "x-3"): count on.
            let base = name;
            name = (seq..)
                .map(|n| format!("{base}-{n}"))
                .find(|n| !self.known(n))
                .expect("a u64 of suffixes outlasts the names ever used");
        }
        Ok(self.seat(name, from.depth + 1, run_id))
    }

    fn seat(&mut self, name: String, depth: u32, run_id: &str) -> &Member {
        self.live.push(Member {
            id: format!("haest-{name}-{run_id}"),
            me: AgentRef { name, depth },
            status: Status::Running,
            stop: CancellationToken::new(),
            suspend: CancellationToken::new(),
            control: None,
            pending: Vec::new(),
            durable: false,
            cwd: None,
            ran_before: false,
        });
        self.live.last().expect("just pushed")
    }

    /// Its agent exists, working in `cwd` (`durable`: its turn is a durable
    /// run): what waited for it is steered in.
    pub(super) fn attach(
        &mut self,
        name: &str,
        control: AgentControl,
        durable: bool,
        cwd: Option<PathBuf>,
    ) {
        if let Some(m) = self.get_mut(name) {
            for text in m.pending.drain(..) {
                control.steer(text);
            }
            m.control = Some(control);
            m.durable = durable;
            m.cwd = cwd;
        }
    }

    /// Its start was refused: it never ran, so it leaves the table AND its
    /// name is free again (one that ran before, a restart or a reopen ago,
    /// keeps its name taken). The messages that waited for it, for a
    /// reopen's to keep with it.
    pub(super) fn forget(&mut self, name: &str) -> Vec<String> {
        let Some(i) = self.live.iter().position(|m| m.me.name == name) else {
            return Vec::new();
        };
        let m = self.live.remove(i);
        if m.ran_before {
            self.finished.insert(m.me.name);
        } else {
            // A fresh member may take the name: it was never let go.
            self.let_go.remove(&m.me.name);
        }
        m.pending
    }

    /// Its turn ended: it leaves the table, its name stays taken. With
    /// `closing` it may be kept next: a message in between waits for that
    /// ([`queue_closing`](Self::queue_closing)).
    pub(super) fn leave(&mut self, name: &str, closing: bool) {
        if let Some(i) = self.live.iter().position(|m| m.me.name == name) {
            let mut m = self.live.remove(i);
            if m.status == Status::Running {
                m.status = Status::Done;
            }
            if closing {
                let closing = Closing::new(m.id);
                self.closing.insert(m.me.name.clone(), closing);
            }
            self.finished.insert(m.me.name);
        }
    }
}

#[cfg(test)]
mod tests;
