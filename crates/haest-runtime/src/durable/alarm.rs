//! The alarm of a turn that waits for a time: armed on the waker, heard
//! by the wall clock, disarmed once.

use haest_core::{
    now_ms,
    run::{Alarm, RunKey},
};

use super::Durable;

impl Durable {
    /// Resolves when the alarm of the turn that waits rings and its time
    /// came by the wall clock. Cancel-safe. Never, while nothing waits.
    pub(crate) async fn alarm(&mut self) {
        loop {
            let Some(run) = self.rang.recv().await else {
                return std::future::pending().await;
            };
            match self.session.waiting() {
                Some(w) if w.run == run && w.due(now_ms()) => return,
                // Rung before its time (a host's waker, a clock that
                // stepped back): armed again, so it rings once more.
                Some(w) if w.run == run => self.arm(false),
                // The alarm of a wait that ended another way rings for nothing.
                _ => {}
            }
        }
    }

    /// The waker armed with the time the turn that waits waits until. Its
    /// ring tells the human the wait is over, unless `said`: they were
    /// told so already (a resume whose wait was over when it opened).
    pub(super) fn arm(&self, said: bool) {
        let Some(waiting) = self.session.waiting() else {
            return;
        };
        let Some(until) = waiting.until else {
            return;
        };
        // The waker keeps the alarm as long as it likes, past a disarm and
        // this conversation (haest-durable's TimerWaker until its executor
        // drops the timer it stopped): it holds the UI, never the hooks,
        // whose session file would stay locked with it.
        let (ring, ui) = (self.ring.clone(), self.hooks.ui().clone());
        let alarm = Alarm::new(waiting.run.clone(), move |run| {
            if !said {
                ui.arrival("The wait is over: the conversation goes on.");
            }
            let _ = ring.send(run.clone());
        });
        self.waker.arm(until, alarm);
        let before = self.armed().replace(waiting.run.clone());
        if let Some(other) = before.filter(|r| *r != waiting.run) {
            self.waker.disarm(&other);
        }
    }

    /// The alarm the waker holds, disarmed: nothing rings for this
    /// conversation after, and what the alarm holds is let go of. Once: a
    /// second call has nothing to disarm.
    pub(crate) fn disarm(&self) {
        if let Some(run) = self.armed().take() {
            self.waker.disarm(&run);
        }
    }

    fn armed(&self) -> std::sync::MutexGuard<'_, Option<RunKey>> {
        // Only this file's code runs under the lock: poisoned is a bug here.
        self.armed.lock().expect("the armed alarm's lock poisoned")
    }
}

/// The conversation ends: its alarm rings for nothing any more.
impl Drop for Durable {
    fn drop(&mut self) {
        self.disarm();
    }
}
