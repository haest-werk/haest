//! The hub's table: every agent whose turn has not ended, and every name ever
//! used. A finished agent leaves (its history with it); only its name stays.

use std::{
    collections::HashSet,
    sync::atomic::{AtomicU64, Ordering},
};

use haest_core::{AgentControl, now_ms};
use tokio_util::sync::CancellationToken;

use super::{AgentError, AgentRef, MAIN_AGENT, SpawnInput, SubagentCaps};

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
}

impl Member {
    pub(super) fn steer(&mut self, text: String) {
        match &self.control {
            Some(c) => c.steer(text),
            None => self.pending.push(text),
        }
    }

    pub(super) fn abort(&self) {
        self.stop.cancel();
        if let Some(c) = &self.control {
            c.abort();
        }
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
}

impl Members {
    pub(super) fn running(&self) -> impl Iterator<Item = &Member> {
        self.live.iter().filter(|m| m.status == Status::Running)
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
    /// started. Refused while a member of that name runs here.
    pub(super) fn restore(
        &mut self,
        name: &str,
        depth: u32,
        run_id: &str,
    ) -> Result<&Member, AgentError> {
        if self.live.iter().any(|m| m.me.name == name) {
            return Err(AgentError::Refused(format!(
                "agent \"{name}\" is already running"
            )));
        }
        self.finished.remove(name);
        Ok(self.seat(name.to_string(), depth, run_id))
    }

    /// `name` was a member's before a restart: no new member gets it.
    pub(super) fn remember(&mut self, name: &str) {
        if !self.live.iter().any(|m| m.me.name == name) {
            self.finished.insert(name.to_string());
        }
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
        });
        self.live.last().expect("just pushed")
    }

    /// Its agent exists: what waited for it is steered in.
    pub(super) fn attach(&mut self, name: &str, control: AgentControl) {
        if let Some(m) = self.get_mut(name) {
            for text in m.pending.drain(..) {
                control.steer(text);
            }
            m.control = Some(control);
        }
    }

    /// Its start was refused: it never ran, so it leaves the table AND its
    /// name is free again. Messages that waited for it go with it.
    pub(super) fn forget(&mut self, name: &str) {
        self.live.retain(|m| m.me.name != name);
    }

    /// Its turn ended: it leaves the table, its name stays taken.
    pub(super) fn leave(&mut self, name: &str) {
        if let Some(i) = self.live.iter().position(|m| m.me.name == name) {
            let mut m = self.live.remove(i);
            if m.status == Status::Running {
                m.status = Status::Done;
            }
            self.finished.insert(m.me.name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> SpawnInput {
        SpawnInput {
            description: "work".into(),
            prompt: String::new(),
            name: Some(name.into()),
            model_spec: None,
            background: true,
            subagent_type: None,
            budget: None,
        }
    }

    fn reserve(members: &mut Members, name: &str) -> String {
        let caps = SubagentCaps {
            max_concurrent: 16,
            ..SubagentCaps::default()
        };
        let m = members.reserve(&AgentRef::main(), &named(name), &caps, "r");
        m.unwrap().me.name.clone()
    }

    #[test]
    fn a_name_is_unique_even_when_the_suffix_it_would_get_was_asked_for() {
        let mut members = Members::default();
        // seq 1, 2, 3: the third "x" would become "x-3", which the first holds.
        let names: Vec<_> = ["x-3", "x", "x", "x-4", "x"]
            .map(|n| reserve(&mut members, n))
            .into();
        let unique: HashSet<_> = names.iter().collect();
        assert_eq!(unique.len(), names.len(), "{names:?}");
        // A finished agent's name stays taken too.
        members.leave("x-3");
        let again = reserve(&mut members, "x-3");
        assert!(!names.contains(&again), "{again} reused");
        // Each name reaches its own member: leaving one leaves exactly it.
        let live = |m: &Members| m.live.iter().map(|m| m.me.name.clone()).collect::<Vec<_>>();
        let before = live(&members);
        members.leave(&names[1]);
        assert_eq!(live(&members).len(), before.len() - 1);
        assert!(!live(&members).contains(&names[1]));
    }

    /// A member StopAgent stopped runs until its turn ends (a tool that
    /// ignores its cancel keeps it going), but it no longer counted toward
    /// `max_concurrent`: one more started beside it.
    #[test]
    fn a_stopped_member_still_winding_down_counts_toward_max_concurrent() {
        let caps = SubagentCaps {
            max_concurrent: 1,
            ..SubagentCaps::default()
        };
        let mut members = Members::default();
        let first = members.reserve(&AgentRef::main(), &named("a"), &caps, "r");
        let first = first.unwrap().me.name.clone();
        members.get_mut(&first).unwrap().status = Status::Stopped;

        let second = members.reserve(&AgentRef::main(), &named("b"), &caps, "r");

        assert!(
            matches!(second, Err(AgentError::TooMany { running: 1, max: 1 })),
            "a second agent started while the stopped one still ran"
        );
        members.leave(&first);
        assert!(
            members
                .reserve(&AgentRef::main(), &named("b"), &caps, "r")
                .is_ok()
        );
    }
}
