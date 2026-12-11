//! Where a running turn's events go: [`TurnSink`].

use std::sync::Arc;

use haest_core::{EventSink, LoopEvent};
use tokio::sync::Notify;

use crate::Hub;

/// The running turn's events on their way to the hub. An event whose
/// message the conversation numbered names it in its frame's `msg`.
pub(super) struct TurnSink {
    pub(super) hub: Hub,
    /// Told, once its frame is out, each time a user message enters the
    /// conversation (steering landed): what waits changed, and the driver
    /// says so.
    pub(super) entered: Arc<Notify>,
}

/// It hands every event on to the hub, a number with it.
#[warn(clippy::missing_trait_methods)]
impl EventSink for TurnSink {
    fn emit(&mut self, ev: LoopEvent) {
        let user = matches!(ev, LoopEvent::User { .. });
        self.hub.event(ev);
        if user {
            self.entered.notify_one();
        }
    }

    fn emit_numbered(&mut self, ev: LoopEvent, number: u64) {
        let user = matches!(ev, LoopEvent::User { .. });
        self.hub.numbered(ev, number);
        if user {
            self.entered.notify_one();
        }
    }
}
