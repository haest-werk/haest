//! A member's seat in the hub's table, given back however its spawn, its
//! resume or its run stops.

use std::sync::PoisonError;

use haest_core::ledger::Hold;

use super::SubagentHub;
use crate::agents::members::Kept;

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
    /// Its run started: it leaves (its name stays taken). Before that it is
    /// forgotten (its name is free again).
    started: bool,
    /// A resume's member: kept again when its start is refused.
    kept: Option<Kept>,
    /// Its budget's USD, free again as it leaves.
    held: Option<Hold>,
}

impl Seat {
    /// The seat `name` just reserved, holding `held`; forgotten unless its
    /// run starts.
    pub(super) fn reserved(hub: &SubagentHub, name: &str, held: Option<Hold>) -> Self {
        Self {
            hub: hub.clone(),
            name: Some(name.to_string()),
            started: false,
            kept: None,
            held,
        }
    }

    /// The seat a resume of `kept` just took again; forgotten, and `kept`
    /// kept again, unless its run starts.
    pub(super) fn resumed(hub: &SubagentHub, kept: Kept) -> Self {
        Self {
            hub: hub.clone(),
            name: Some(kept.me.name.clone()),
            started: false,
            kept: Some(kept),
            held: None,
        }
    }

    /// The same, holding `held` too.
    pub(super) fn holding(mut self, held: Option<Hold>) -> Self {
        self.held = held;
        self
    }

    /// Its run starts: from here on it leaves, never forgotten.
    pub(super) fn started(mut self) -> Self {
        self.started = true;
        self.kept = None;
        self
    }

    /// Its turn ended: it leaves now, `kept` to be resumed when it stopped
    /// at a cap. How many resumes it has left (0: none, or not kept).
    pub(super) fn leave(mut self, kept: Option<Kept>) -> u32 {
        let Some(name) = self.name.take() else {
            return 0;
        };
        let mut members = self.hub.lock_members();
        members.leave(&name);
        kept.map_or(0, |k| members.keep(k, self.hub.0.caps.resumes))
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
        if self.started {
            members.leave(&name);
        } else {
            members.forget(&name);
            if let Some(kept) = self.kept.take() {
                members.keep(kept, self.hub.0.caps.resumes);
            }
        }
    }
}
