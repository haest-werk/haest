//! The terminal showing the conversation's stream as it goes by, and
//! drawing its spinner meanwhile.

use std::{sync::Arc, time::Instant};

use haest::session::Subscription;
use tokio::{task::JoinHandle, time::MissedTickBehavior};

use super::{Shown, TermUi};
use crate::render::SPIN_EVERY;

/// Tells the [`TermUi`] the stream has been shown to its end when dropped:
/// when [`show`] is done, or its task ends any other way.
struct ShownToTheEnd(Arc<TermUi>);

impl Drop for ShownToTheEnd {
    fn drop(&mut self) {
        self.0.shown.send_replace(Shown::ToTheEnd);
    }
}

/// `ui`'s terminal shows `sub`, frame by frame, until the stream closes,
/// and tells `ui` how far it got after each. The spinner is drawn after
/// each frame, and every [`SPIN_EVERY`] while it spins.
pub(crate) fn show(ui: &Arc<TermUi>, mut sub: Subscription) -> JoinHandle<()> {
    let done = ShownToTheEnd(ui.clone());
    tokio::spawn(async move {
        let term = &done.0.term;
        let mut ticks = tokio::time::interval(SPIN_EVERY);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut spinning = false;
        loop {
            tokio::select! {
                frame = sub.recv() => {
                    let Some(frame) = frame else { break };
                    spinning = term.lock().unwrap().show_frame(&frame, Instant::now());
                    // In seq order; a gap's is the last frame given.
                    done.0.shown.send_replace(Shown::Through(frame.seq));
                }
                _ = ticks.tick(), if spinning => {
                    spinning = term.lock().unwrap().tick(Instant::now());
                }
            }
        }
        if let Ok(mut term) = term.lock() {
            term.ended();
        }
    })
}
