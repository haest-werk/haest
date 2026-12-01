//! Concurrency for the tool calls one Code run makes: a call that changes
//! anything runs ALONE, read-only calls share the gate up to a cap. The same rule
//! haest-core's loop applies to a model's batch, held per call instead of per batch.
//! A tool that [`runs_together`](haest_core::Tool::runs_together) though it
//! is not read-only (a subagent) runs BESIDE the others, held to its own caps.
//!
//! [`CallGate`] is what the Code tool holds for each run.

use std::{
    future::Future,
    pin::pin,
    sync::{Mutex, MutexGuard},
};

use haest_core::Tool;
use tokio::sync::Notify;

#[derive(Default)]
struct State {
    reads: usize,
    beside: usize,
    writing: bool,
}

/// How a call goes through the [`CallGate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pass {
    /// It changes something: it runs alone.
    Alone,
    /// It only reads: it runs with other reads, up to the gate's cap.
    Shared,
    /// It runs with every call but one that runs alone, and the gate does
    /// not cap how many: the tool holds itself to its own caps (a subagent
    /// hub refuses one over its count).
    Beside,
}

impl Pass {
    /// How a call of `tool` goes through.
    pub(crate) fn of(tool: &dyn Tool) -> Self {
        match (tool.read_only(), tool.runs_together()) {
            (true, _) => Self::Shared,
            (false, true) => Self::Beside,
            (false, false) => Self::Alone,
        }
    }
}

/// A readers-writer gate for tool calls: an exclusive call (one that writes)
/// runs alone, shared calls (reads) run together up to a cap, calls beside
/// run together with any but an exclusive one.
///
/// A write waits for every call in flight to finish, and while it runs
/// nothing else starts. Waiters are not queued in order: when the gate frees,
/// any of them may go first.
pub(crate) struct CallGate {
    max_reads: usize,
    state: Mutex<State>,
    changed: Notify,
}

/// Gives the gate back however the call ends: finished, failed, or dropped mid-way.
struct Held<'a> {
    gate: &'a CallGate,
    pass: Pass,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut s = self.gate.state();
        match self.pass {
            Pass::Alone => s.writing = false,
            Pass::Shared => s.reads -= 1,
            Pass::Beside => s.beside -= 1,
        }
        drop(s);
        self.gate.changed.notify_waiters();
    }
}

impl CallGate {
    /// A gate that lets at most `max_reads` shared calls run at once. With 0,
    /// no shared call ever starts.
    pub(crate) fn new(max_reads: usize) -> Self {
        Self {
            max_reads,
            state: Mutex::default(),
            changed: Notify::new(),
        }
    }

    /// Runs `call` once the gate lets it through as `pass` says. Returns
    /// what `call` returns.
    ///
    /// The place is given back however the call ends: finished, panicked, or
    /// the returned future dropped mid-way (a cancelled run). Dropping it
    /// while it still waits takes no place at all.
    pub(crate) async fn run<T>(&self, pass: Pass, call: impl Future<Output = T>) -> T {
        let _held = self.enter(pass).await;
        call.await
    }

    /// Who is through the gate. Its lock is held only to count, never while a
    /// call runs, so a poisoned one is a bug here.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("the call gate's lock poisoned")
    }

    async fn enter(&self, pass: Pass) -> Held<'_> {
        loop {
            // Registered BEFORE the check, so a release between check and wait still wakes us.
            let mut changed = pin!(self.changed.notified());
            changed.as_mut().enable();
            {
                let mut s = self.state();
                let busy = s.writing
                    || match pass {
                        Pass::Alone => s.reads > 0 || s.beside > 0,
                        Pass::Shared => s.reads >= self.max_reads,
                        Pass::Beside => false,
                    };
                if !busy {
                    match pass {
                        Pass::Alone => s.writing = true,
                        Pass::Shared => s.reads += 1,
                        Pass::Beside => s.beside += 1,
                    }
                    return Held { gate: self, pass };
                }
            }
            changed.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        pin::Pin,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use super::*;

    async fn probe(gate: &CallGate, pass: Pass, live: &AtomicUsize, peak: &AtomicUsize) {
        gate.run(pass, async {
            peak.fetch_max(live.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(10)).await;
            live.fetch_sub(1, Ordering::SeqCst);
        })
        .await;
    }

    async fn peak_of(gate: &CallGate, pass: Pass, n: usize) -> usize {
        let (live, peak) = (AtomicUsize::new(0), AtomicUsize::new(0));
        futures::future::join_all((0..n).map(|_| probe(gate, pass, &live, &peak))).await;
        peak.load(Ordering::SeqCst)
    }

    /// Whether `call` is still waiting at the gate 30 ms on; the call, to finish.
    async fn waits<F: Future>(call: Pin<&mut F>) -> bool {
        tokio::time::timeout(Duration::from_millis(30), call)
            .await
            .is_err()
    }

    #[tokio::test]
    async fn writes_run_alone_and_reads_share_up_to_the_cap() {
        let gate = CallGate::new(3);
        assert_eq!(peak_of(&gate, Pass::Alone, 4).await, 1);
        assert_eq!(peak_of(&gate, Pass::Shared, 6).await, 3);
    }

    #[tokio::test]
    async fn a_write_waits_for_the_reads_and_a_dropped_call_gives_the_gate_back() {
        let gate = Arc::new(CallGate::new(8));
        let held = gate.clone();
        let reading = tokio::spawn(async move {
            held.run(Pass::Shared, tokio::time::sleep(Duration::from_secs(60)))
                .await;
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        let write = gate.run(Pass::Alone, async { "wrote" });
        let mut write = pin!(write);
        assert!(waits(write.as_mut()).await);
        reading.abort();
        assert_eq!(write.await, "wrote");
    }

    #[tokio::test]
    async fn calls_beside_are_not_held_to_the_read_cap_and_a_write_waits_for_them() {
        let gate = Arc::new(CallGate::new(2));
        assert_eq!(peak_of(&gate, Pass::Beside, 5).await, 5);

        let held = gate.clone();
        let beside = tokio::spawn(async move {
            held.run(Pass::Beside, tokio::time::sleep(Duration::from_secs(60)))
                .await;
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        let read = gate.run(Pass::Shared, async { "read" });
        assert_eq!(read.await, "read", "a read goes beside it");
        let write = gate.run(Pass::Alone, async { "wrote" });
        let mut write = pin!(write);
        assert!(waits(write.as_mut()).await, "a write waits for it");
        beside.abort();
        assert_eq!(write.await, "wrote");
    }

    #[tokio::test]
    async fn a_call_beside_waits_for_a_write() {
        let gate = Arc::new(CallGate::new(8));
        let held = gate.clone();
        let writing = tokio::spawn(async move {
            held.run(Pass::Alone, tokio::time::sleep(Duration::from_secs(60)))
                .await;
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        let beside = gate.run(Pass::Beside, async { "beside" });
        let mut beside = pin!(beside);
        assert!(waits(beside.as_mut()).await);
        writing.abort();
        assert_eq!(beside.await, "beside");
    }
}
