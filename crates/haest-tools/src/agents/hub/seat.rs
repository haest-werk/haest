//! A member's seat in the hub's table, given back however its spawn, its
//! reopen or its run stops.

use std::{mem, sync::PoisonError};

use haest_core::{Message, ledger::Hold};

use super::SubagentHub;
use crate::agents::members::Kept;

/// Where a seat is in its member's life.
enum State {
    /// A spawn's, before its run starts: forgotten if it never does (its
    /// name free again).
    Reserved,
    /// A reopen's, before its run starts: forgotten and kept again if it
    /// never does, with what reached it meanwhile.
    Reopened(Kept),
    /// Its run started: it leaves (its name stays taken).
    Started,
}

/// A member's place in the hub's table, and the USD its budget holds, given
/// back however its spawn or its run stops: at its end, or when its future
/// is dropped (a host's timeout, a runtime shutting down) or a panic unwinds
/// through it (the host's `start_member`, or one of its callbacks). Without
/// it the member stays Running for good, and `max_concurrent` refuses every
/// later spawn.
pub(super) struct Seat {
    hub: SubagentHub,
    /// None once given back.
    name: Option<String>,
    state: State,
    /// Its budget's USD, free again when the seat drops, after it left.
    _held: Option<Hold>,
}

impl Seat {
    /// The seat `name` just reserved, holding `held`; forgotten unless its
    /// run starts.
    pub(super) fn reserved(hub: &SubagentHub, name: &str, held: Option<Hold>) -> Self {
        Self {
            hub: hub.clone(),
            name: Some(name.to_string()),
            state: State::Reserved,
            _held: held,
        }
    }

    /// The seat a reopen of `kept` just took again, holding `held`;
    /// forgotten, and `kept` kept again, unless its run starts.
    pub(super) fn reopened(hub: &SubagentHub, kept: Kept, held: Option<Hold>) -> Self {
        Self {
            hub: hub.clone(),
            name: Some(kept.me.name.clone()),
            state: State::Reopened(kept),
            _held: held,
        }
    }

    /// A reopen's kept history, its new turn's start; empty for a spawn's.
    /// Waits for an idle tick on it to stop (its resume stopped it).
    pub(super) async fn history(&self) -> Vec<Message> {
        match &self.state {
            State::Reopened(kept) => kept.history().await.unwrap_or_default(),
            State::Reserved | State::Started => Vec::new(),
        }
    }

    /// A reopen's history is on disk, not here: the generation to read
    /// before the run starts.
    pub(super) fn on_disk(&self) -> Option<u32> {
        match &self.state {
            State::Reopened(kept) if kept.agent.is_none() => Some(kept.reopened),
            _ => None,
        }
    }

    /// Its run starts: from here on it leaves, never forgotten.
    pub(super) fn started(mut self) -> Self {
        self.state = State::Started;
        self
    }

    /// Its turn ended: it leaves now, its name taken.
    pub(super) fn leave(mut self) {
        if let Some(name) = self.name.take() {
            // With resumes on, it may be kept next: a message meanwhile waits.
            let closing = self.hub.0.caps.resumes > 0;
            self.hub.lock_members().leave(&name, closing);
        }
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        let Some(name) = self.name.take() else {
            return;
        };
        // This runs while a panic unwinds too: a poisoned table is still the
        // table, and a second panic here would abort the process.
        let members = &self.hub.0.members;
        let mut members = members.lock().unwrap_or_else(PoisonError::into_inner);
        match mem::replace(&mut self.state, State::Started) {
            State::Started => members.leave(&name, false),
            State::Reserved => drop(members.forget(&name)),
            State::Reopened(mut kept) => {
                kept.pending.extend(members.forget(&name));
                let with_agent = kept.agent.is_some();
                members.keep(kept, self.hub.0.caps.resumes);
                drop(members);
                // Kept again on its agent: its idle ticks go on (T154).
                if with_agent {
                    self.hub.kept_with_agent();
                }
            }
        }
    }
}
