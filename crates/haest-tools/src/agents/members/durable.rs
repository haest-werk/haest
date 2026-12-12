//! The table's durable side: a member that ran before a restart taking its
//! seat again, the answers owed to a durable starter, and those held for a
//! starter that is not back yet.

use std::mem;

use haest_core::run::Recorder;

use super::{AgentError, Member, Members};

/// EXPERIMENTAL: a durable background member whose answer its starter has
/// not taken in yet: noted handed on its call's `recorder` once it has, so a
/// resume before that hands it back again.
pub(super) struct Owed {
    pub name: String,
    pub recorder: Recorder,
    /// None until it answered.
    pub answer: Option<String>,
}

impl Members {
    /// A member that ran before a restart takes its seat again under its
    /// own `name`, at `depth`: it already counted toward the caps when it
    /// started. What it had not read when it stopped (`unread`), then the
    /// answers held for it, wait for its agent. Refused while a member of
    /// that name runs here.
    pub(in crate::agents) fn restore(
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
    pub(in crate::agents) fn remember(&mut self, name: &str) {
        if !self.live.iter().any(|m| m.me.name == name) {
            self.finished.insert(name.to_string());
        }
    }

    /// `name` comes back (a resume takes it on, or its call goes on with
    /// it): an answer for it waits for it meanwhile.
    pub(in crate::agents) fn await_back(&mut self, name: &str) {
        self.awaited.insert(name.to_string());
    }

    /// Whether an answer for `name` waits for it to come back.
    pub(in crate::agents) fn awaits(&self, name: &str) -> bool {
        self.awaited.contains(name)
    }

    /// `text` waits for `starter` to come back.
    pub(in crate::agents) fn hold(&mut self, starter: &str, text: String) {
        self.held.push((starter.to_string(), text));
    }

    /// Nothing waits for a starter any more: the answers held, for main.
    pub(in crate::agents) fn stop_awaiting(&mut self) -> Vec<String> {
        self.awaited.clear();
        mem::take(&mut self.held)
            .into_iter()
            .map(|(_, t)| t)
            .collect()
    }

    /// The durable background member `name`'s answer is owed to its
    /// starter, noted handed on `recorder` once taken in.
    pub(in crate::agents) fn owe(&mut self, name: &str, recorder: Recorder) {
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
    pub(in crate::agents) fn answered(&mut self, name: &str, text: &str) {
        let owed = self.owed.iter_mut().find(|o| o.name == name);
        if let Some(o) = owed.filter(|o| o.answer.is_none()) {
            o.answer = Some(text.to_string());
        }
    }

    /// The answers `taken` holds were taken in: their recorders, owed no
    /// more.
    pub(in crate::agents) fn taken_in(&mut self, taken: &str) -> Vec<Recorder> {
        let (done, owed) = mem::take(&mut self.owed)
            .into_iter()
            .partition(|o| o.answer.as_deref().is_some_and(|a| taken.contains(a)));
        self.owed = owed;
        done.into_iter().map(|o: Owed| o.recorder).collect()
    }

    /// Every answer owed, done with (the conversation's turn ended): their
    /// recorders.
    pub(in crate::agents) fn owed_none(&mut self) -> Vec<Recorder> {
        mem::take(&mut self.owed)
            .into_iter()
            .map(|o| o.recorder)
            .collect()
    }
}
