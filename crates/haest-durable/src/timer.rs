//! [`TimerWaker`]: the default [`Waker`], tokio timers in the process.

use std::{
    collections::HashMap,
    fmt,
    sync::{Mutex, MutexGuard},
    time::Duration,
};

use haest_core::{
    now_ms,
    run::{Alarm, RunKey, Waker},
};
use tokio::task::AbortHandle;

/// EXPERIMENTAL: a [`Waker`] over tokio timers, in the process: each armed
/// run's alarm rings when its time comes, at once when that is past. The
/// timers die with the process; a process that starts arms again what its
/// runs still wait for (haest-runtime does), so a wait whose time passed
/// while nothing ran rings at once then.
///
/// [`arm`](Waker::arm) must be called inside a tokio runtime with its timer
/// on. Dropped, it stops every timer it holds.
///
/// # Examples
///
/// ```
/// use std::sync::{Arc, Mutex};
///
/// use haest_core::{now_ms, run::{Alarm, RunKey, Waker}};
/// use haest_durable::TimerWaker;
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let waker = TimerWaker::new();
/// let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
/// let alarm = Alarm::new(RunKey::new("s1/2"), move |run| { let _ = tx.send(run.clone()); });
/// waker.arm(now_ms() + 20, alarm);
/// assert_eq!(rx.recv().await, Some(RunKey::new("s1/2")));
/// # }
/// ```
#[derive(Default)]
pub struct TimerWaker {
    armed: Mutex<HashMap<RunKey, AbortHandle>>,
}

/// The runs it holds an alarm for.
impl fmt::Debug for TimerWaker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let runs: Vec<RunKey> = self.lock().keys().cloned().collect();
        f.debug_struct("TimerWaker").field("armed", &runs).finish()
    }
}

impl TimerWaker {
    /// A waker with no alarm armed.
    pub fn new() -> Self {
        Self::default()
    }

    /// Held only to put or take a handle, so a poisoned lock is a bug here.
    fn lock(&self) -> MutexGuard<'_, HashMap<RunKey, AbortHandle>> {
        self.armed.lock().expect("the timer waker's lock poisoned")
    }
}

impl Waker for TimerWaker {
    fn arm(&self, at_ms: u64, alarm: Alarm) {
        let delay = Duration::from_millis(at_ms.saturating_sub(now_ms()));
        let run = alarm.run().clone();
        let task = tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            alarm.ring();
        });
        if let Some(old) = self.lock().insert(run, task.abort_handle()) {
            old.abort();
        }
    }

    fn disarm(&self, run: &RunKey) {
        if let Some(task) = self.lock().remove(run) {
            task.abort();
        }
    }
}

impl Drop for TimerWaker {
    fn drop(&mut self) {
        for (_, task) in self.lock().drain() {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn alarm(run: &str) -> (Alarm, tokio::sync::mpsc::UnboundedReceiver<RunKey>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let alarm = Alarm::new(RunKey::new(run), move |r| {
            let _ = tx.send(r.clone());
        });
        (alarm, rx)
    }

    #[tokio::test]
    async fn a_time_already_past_rings_at_once() {
        let waker = TimerWaker::new();
        let (a, mut rx) = alarm("r");
        waker.arm(0, a);
        assert_eq!(rx.recv().await, Some(RunKey::new("r")));
    }

    #[tokio::test]
    async fn a_disarmed_or_replaced_alarm_does_not_ring() {
        let waker = Arc::new(TimerWaker::new());
        let (a, mut rx) = alarm("r");
        waker.arm(now_ms() + 30, a);
        waker.disarm(&RunKey::new("r"));
        let (b, mut later) = alarm("r");
        let (c, mut sooner) = alarm("r");
        waker.arm(now_ms() + 60_000, b);
        waker.arm(now_ms() + 30, c);
        assert_eq!(sooner.recv().await, Some(RunKey::new("r")));
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(rx.try_recv().is_err(), "disarmed");
        assert!(later.try_recv().is_err(), "replaced");
    }
}
