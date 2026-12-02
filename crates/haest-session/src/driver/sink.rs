//! Where a running turn's events go: [`TurnSink`].

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use haest_core::{EventSink, LoopEvent};

use crate::Hub;

/// The running turn's events on their way to the hub, its user messages
/// counted (a steer landed if one came after it). An event whose message
/// the conversation numbered names it in its frame's `msg`.
pub(super) struct TurnSink {
    pub(super) hub: Hub,
    pub(super) users: Arc<AtomicUsize>,
}

impl TurnSink {
    fn count(&self, ev: &LoopEvent) {
        if matches!(ev, LoopEvent::User { .. }) {
            self.users.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// It hands every event on to the hub, a number with it.
#[warn(clippy::missing_trait_methods)]
impl EventSink for TurnSink {
    fn emit(&mut self, ev: LoopEvent) {
        self.count(&ev);
        self.hub.event(ev);
    }

    fn emit_numbered(&mut self, ev: LoopEvent, number: u64) {
        self.count(&ev);
        self.hub.numbered(ev, number);
    }
}
