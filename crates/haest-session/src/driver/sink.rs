//! Where a running turn's events go: [`TurnSink`].

use haest_core::{EventSink, LoopEvent};

use crate::Hub;

/// The running turn's events on their way to the hub. An event whose
/// message the conversation numbered names it in its frame's `msg`.
pub(super) struct TurnSink {
    pub(super) hub: Hub,
}

/// It hands every event on to the hub, a number with it.
#[warn(clippy::missing_trait_methods)]
impl EventSink for TurnSink {
    fn emit(&mut self, ev: LoopEvent) {
        self.hub.event(ev);
    }

    fn emit_numbered(&mut self, ev: LoopEvent, number: u64) {
        self.hub.numbered(ev, number);
    }
}
