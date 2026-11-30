//! A turn as part of a durable run: its `turn` records.

use super::Turn;
use crate::{
    messages::Usage,
    run::{Journal, TurnState},
};

impl Turn<'_> {
    /// The same turn as part of a durable run: its records go to `journal`
    /// too, and `usage` is what it spent before a resume.
    pub(in crate::agent) fn journaled(mut self, journal: Journal, usage: Usage) -> Self {
        self.journal = Some(journal);
        self.usage = usage;
        self
    }

    /// A durable run's `turn` record: what the caps count now.
    pub(in crate::agent) fn record_turn(&self) {
        if let Some(j) = &self.journal {
            j.turn(self.guard.state(&self.usage));
        }
    }

    /// What the caps count now, the time aside: what a `turn` record says
    /// that the one before it may not have.
    pub(in crate::agent) fn counts(&self) -> TurnState {
        let mut state = self.guard.state(&self.usage);
        state.elapsed_ms = 0;
        state
    }
}
