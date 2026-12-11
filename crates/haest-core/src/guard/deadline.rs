//! A turn's wall-clock cap, on the host's clock: what is left of it, its
//! gauge, and when it is reached. The loop races a running step against
//! that (`agent/turn/in_time.rs`), so a model call or a tool call that runs
//! across the cap is cut there, not at the next step boundary.

use std::time::Duration;

use super::{Gauge, Stop, TurnGuard};
use crate::{caps::TurnCaps, deps::ClockRef, threshold::minutes};

/// The longest one wait sleeps before it reads the host's clock again: a
/// sleep counts on the machine's monotonic clock, which stops while the
/// machine sleeps, and the cap counts on the host's.
const RECHECK: Duration = Duration::from_secs(30);

/// The shortest one wait sleeps: a host clock that stands still (a paused
/// run) does not make it spin.
const FLOOR: Duration = Duration::from_millis(10);

/// The moment a turn's time cap is reached, on the host's [`Clock`](crate::Clock).
pub(crate) struct Deadline {
    clock: ClockRef,
    /// The host clock's reading at the cap, in milliseconds since the epoch.
    at_ms: u64,
}

impl Deadline {
    /// Whether the host's clock reads the cap already.
    pub(crate) fn passed(&self) -> bool {
        self.clock.now_ms() >= self.at_ms
    }

    /// Returns once the host's clock reads the cap. A clock that stands
    /// still (a host that paused the run) holds it back; one that jumps
    /// ahead is seen within [`RECHECK`].
    pub(crate) async fn reached(&self) {
        loop {
            let left = self.at_ms.saturating_sub(self.clock.now_ms());
            if left == 0 {
                return;
            }
            let nap = Duration::from_millis(left).clamp(FLOOR, RECHECK);
            tokio::time::sleep(nap).await;
        }
    }
}

impl TurnGuard {
    /// What is left of the turn's wall-clock cap now; None when uncapped.
    pub(crate) fn time_left(&self, caps: Option<&TurnCaps>) -> Option<Duration> {
        let cap = caps?.max_turn_time;
        let elapsed = self.clock.now_ms().saturating_sub(self.started);
        (!cap.is_zero()).then(|| cap.saturating_sub(Duration::from_millis(elapsed)))
    }

    /// The wall-clock cap, on the host's clock.
    pub(super) fn time_gauge(&self, l: &TurnCaps) -> Gauge {
        let elapsed = self.clock.now_ms().saturating_sub(self.started) as f64;
        let cap = l.max_turn_time.as_millis() as f64;
        Gauge {
            used: elapsed,
            cap,
            stop: format!(
                "it ran for {}, the cap is {}.",
                minutes(elapsed / 1000.0),
                minutes(cap / 1000.0)
            ),
            limit: l.time_limit(),
        }
    }

    /// When the turn's time cap under `caps` is reached; None when uncapped.
    pub(crate) fn deadline(&self, caps: &TurnCaps) -> Option<Deadline> {
        let cap = caps.max_turn_time;
        let cap_ms = u64::try_from(cap.as_millis()).unwrap_or(u64::MAX);
        (!cap.is_zero()).then(|| Deadline {
            clock: self.clock.clone(),
            at_ms: self.started.saturating_add(cap_ms),
        })
    }

    /// The stop for a turn [`Deadline::reached`] cut: its time cap, as
    /// [`stop`](Self::stop) words it between steps.
    pub(crate) fn time_stop(&self, caps: &TurnCaps) -> Stop {
        self.stop_at(&self.time_gauge(caps))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::time::Instant;

    use super::*;
    use crate::{caps::TurnCaps, remedy::Remedies};

    fn caps(secs: u64) -> TurnCaps {
        TurnCaps {
            max_turn_time: Duration::from_secs(secs),
            ..TurnCaps::default()
        }
    }

    /// A host's clock on tokio's paused time that stands still while the
    /// host pauses the run.
    struct Pausable {
        start: Instant,
        /// Time spent paused, and since when it is paused now.
        paused: Mutex<(Duration, Option<Instant>)>,
    }

    impl Pausable {
        fn set(&self, pause: bool) {
            let mut p = self.paused.lock().unwrap();
            match (pause, p.1) {
                (true, None) => p.1 = Some(Instant::now()),
                (false, Some(since)) => *p = (p.0 + since.elapsed(), None),
                _ => {}
            }
        }
    }

    impl crate::Clock for Pausable {
        fn now_ms(&self) -> u64 {
            let p = self.paused.lock().unwrap();
            let now = p.1.unwrap_or_else(Instant::now);
            let ran = (now - self.start).saturating_sub(p.0);
            1_000_000 + u64::try_from(ran.as_millis()).unwrap()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_cap_is_reached_on_the_hosts_clock_and_a_paused_clock_holds_it_back() {
        let clock = Arc::new(Pausable {
            start: Instant::now(),
            paused: Mutex::default(),
        });
        let guard = TurnGuard::new(clock.clone(), None, Remedies::default());
        let deadline = guard.deadline(&caps(60)).unwrap();
        let start = Instant::now();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(20)).await;
            clock.set(true);
            tokio::time::sleep(Duration::from_secs(100)).await;
            clock.set(false);
        });
        // 20 s, paused for 100, then the 40 s left.
        deadline.reached().await;
        let took = start.elapsed();
        assert!(
            took >= Duration::from_secs(160) && took <= Duration::from_secs(161),
            "{took:?}"
        );
    }

    #[test]
    fn no_time_cap_no_deadline() {
        let guard = TurnGuard::new(|| 0, None, Remedies::default());
        assert!(guard.deadline(&caps(0)).is_none());
    }

    #[test]
    fn a_deadline_has_passed_once_the_clock_reads_it() {
        let now = Arc::new(Mutex::new(1_000_000_u64));
        let read = now.clone();
        let guard = TurnGuard::new(move || *read.lock().unwrap(), None, Remedies::default());
        let deadline = guard.deadline(&caps(60)).unwrap();
        assert!(!deadline.passed());
        *now.lock().unwrap() += 60_000;
        assert!(deadline.passed());
    }
}
