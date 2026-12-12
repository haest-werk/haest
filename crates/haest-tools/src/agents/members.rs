//! The hub's table: every agent whose turn has not ended, and every name ever
//! used. A finished agent leaves; only its name stays, and while
//! `subagent_resumes` is above 0 its history too, to be reopened from
//! (kept.rs).

use std::{
    collections::{HashMap, HashSet},
    mem,
    sync::atomic::{AtomicU64, Ordering},
};

use haest_core::{AgentControl, now_ms, run::Recorder};
use tokio_util::sync::CancellationToken;

use super::{AgentError, AgentRef, MAIN_AGENT, SpawnInput, SubagentCaps};

mod kept;

#[cfg(test)]
pub(super) use kept::KEPT_MAX;
pub(super) use kept::{Closing, Kept, Reseated};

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

/// EXPERIMENTAL: a durable background member whose answer its starter has
/// not taken in yet: noted handed on its call's `recorder` once it has, so a
/// resume before that hands it back again.
pub(super) struct Owed {
    pub name: String,
    pub recorder: Recorder,
    /// None until it answered.
    pub answer: Option<String>,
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
    /// Members kept, then pushed out by newer ones ([`KEPT_MAX`]): their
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

    /// A member that ran before a restart takes its seat again under its
    /// own `name`, at `depth`: it already counted toward the caps when it
    /// started. What it had not read when it stopped (`unread`), then the
    /// answers held for it, wait for its agent. Refused while a member of
    /// that name runs here.
    pub(super) fn restore(
        &mut self,
        name: &str,
        depth: u32,
        run_id: &str,
        unread: Option<String>,
    ) -> Result<&Member, AgentError> {
        if self.live.iter().any(|m| m.me.name == name) {
            return Err(AgentError::Refused(format!(
                "agent \"{name}\" is already running"
            )));
        }
        self.finished.remove(name);
        // Its durable run is its one owner while it runs (kept again at its end).
        self.kept.retain(|k| k.me.name != name);
        self.awaited.remove(name);
        let (held, others) = mem::take(&mut self.held)
            .into_iter()
            .partition(|(to, _)| to == name);
        self.held = others;
        let pending = unread.into_iter().chain(held.into_iter().map(|(_, t)| t));
        let pending: Vec<String> = pending.collect();
        let at = self.live.len();
        self.seat(name.to_string(), depth, run_id);
        self.live[at].pending = pending;
        self.live[at].ran_before = true;
        Ok(&self.live[at])
    }

    /// `name` was a member's before a restart: no new member gets it.
    pub(super) fn remember(&mut self, name: &str) {
        if !self.live.iter().any(|m| m.me.name == name) {
            self.finished.insert(name.to_string());
        }
    }

    /// `name` comes back (a resume takes it on, or its call goes on with
    /// it): an answer for it waits for it meanwhile.
    pub(super) fn await_back(&mut self, name: &str) {
        self.awaited.insert(name.to_string());
    }

    /// Whether an answer for `name` waits for it to come back.
    pub(super) fn awaits(&self, name: &str) -> bool {
        self.awaited.contains(name)
    }

    /// `text` waits for `starter` to come back.
    pub(super) fn hold(&mut self, starter: &str, text: String) {
        self.held.push((starter.to_string(), text));
    }

    /// Nothing waits for a starter any more: the answers held, for main.
    pub(super) fn stop_awaiting(&mut self) -> Vec<String> {
        self.awaited.clear();
        mem::take(&mut self.held)
            .into_iter()
            .map(|(_, t)| t)
            .collect()
    }

    /// The durable background member `name`'s answer is owed to its
    /// starter, noted handed on `recorder` once taken in.
    pub(super) fn owe(&mut self, name: &str, recorder: Recorder) {
        self.owed.retain(|o| o.name != name);
        self.owed.push(Owed {
            name: name.to_string(),
            recorder,
            answer: None,
        });
    }

    /// `name` answered `text`: owed till its starter takes it in. Its first
    /// answer only: a reopen's later one (outside any durable run) never
    /// takes the place of one not taken in yet, whose recorder would then
    /// never be noted handed.
    pub(super) fn answered(&mut self, name: &str, text: &str) {
        let owed = self.owed.iter_mut().find(|o| o.name == name);
        if let Some(o) = owed.filter(|o| o.answer.is_none()) {
            o.answer = Some(text.to_string());
        }
    }

    /// The answers `taken` holds were taken in: their recorders, owed no
    /// more.
    pub(super) fn taken_in(&mut self, taken: &str) -> Vec<Recorder> {
        let (done, owed) = mem::take(&mut self.owed)
            .into_iter()
            .partition(|o| o.answer.as_deref().is_some_and(|a| taken.contains(a)));
        self.owed = owed;
        done.into_iter().map(|o: Owed| o.recorder).collect()
    }

    /// Every answer owed, done with (the conversation's turn ended): their
    /// recorders.
    pub(super) fn owed_none(&mut self) -> Vec<Recorder> {
        mem::take(&mut self.owed)
            .into_iter()
            .map(|o| o.recorder)
            .collect()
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
            ran_before: false,
        });
        self.live.last().expect("just pushed")
    }

    /// Its agent exists (`durable`: its turn is a durable run): what waited
    /// for it is steered in.
    pub(super) fn attach(&mut self, name: &str, control: AgentControl, durable: bool) {
        if let Some(m) = self.get_mut(name) {
            for text in m.pending.drain(..) {
                control.steer(text);
            }
            m.control = Some(control);
            m.durable = durable;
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
                let (id, queue) = (m.id, Vec::new());
                self.closing
                    .insert(m.me.name.clone(), Closing { id, queue });
            }
            self.finished.insert(m.me.name);
        }
    }

    /// `text` for `name`, whose turn just ended and whose keeping is not
    /// decided: it waits, never refused. The member's id, for the parent's
    /// card; None when `name` is not closing.
    pub(super) fn queue_closing(&mut self, name: &str, text: String) -> Option<String> {
        let c = self.closing.get_mut(name)?;
        c.queue.push(text);
        Some(c.id.clone())
    }

    /// `name` was not kept: what waited for it, to be told to its starter.
    pub(super) fn release(&mut self, name: &str) -> Vec<String> {
        self.closing
            .remove(name)
            .map(|c| c.queue)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests;
