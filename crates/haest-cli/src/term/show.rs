//! The terminal showing the conversation's stream as it goes by, and
//! drawing its spinner meanwhile.

use std::{sync::Arc, time::Instant};

use haest::session::Subscription;
use tokio::{task::JoinHandle, time::MissedTickBehavior};

use super::TermUi;
use crate::render::SPIN_EVERY;

/// Tells the [`TermUi`] the stream has been shown to its end when dropped:
/// when [`show`] is done, or its task ends any other way.
struct ShownToTheEnd(Arc<TermUi>);

impl Drop for ShownToTheEnd {
    fn drop(&mut self) {
        self.0.shown.send_replace(true);
    }
}

/// `ui`'s terminal shows `sub`, frame by frame, until the stream closes,
/// and draws its spinner every [`SPIN_EVERY`] while it spins.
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
                    let mut term = term.lock().unwrap();
                    term.frame(&frame);
                    spinning = term.spinning();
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
