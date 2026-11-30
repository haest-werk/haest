//! When a waiting durable run wakes: the [`Waker`] plug point, and the
//! [`Alarm`] it rings.

use std::{fmt, sync::Arc};

use super::RunKey;

/// What rings when a waiting run's time comes: handed to a [`Waker`] for
/// each wait. Cheap to clone; ringing it twice is the same as once to a
/// host that goes on with the run once.
///
/// # Examples
///
/// ```
/// use std::sync::{Arc, Mutex};
///
/// use haest_core::run::{Alarm, RunKey};
///
/// let rung = Arc::new(Mutex::new(Vec::new()));
/// let seen = rung.clone();
/// let alarm = Alarm::new(RunKey::new("s1/3"), move |run| seen.lock().unwrap().push(run.clone()));
/// alarm.ring();
/// assert_eq!(*rung.lock().unwrap(), [RunKey::new("s1/3")]);
/// ```
#[derive(Clone)]
pub struct Alarm {
    run: RunKey,
    ring: Arc<dyn Fn(&RunKey) + Send + Sync>,
}

/// The run it is for.
impl fmt::Debug for Alarm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Alarm").field(&self.run).finish()
    }
}

impl Alarm {
    /// The alarm of `run`: ringing it calls `ring` with the run's key.
    pub fn new(run: RunKey, ring: impl Fn(&RunKey) + Send + Sync + 'static) -> Self {
        Self {
            run,
            ring: Arc::new(ring),
        }
    }

    /// The run that waits.
    pub fn run(&self) -> &RunKey {
        &self.run
    }

    /// Its time came: the host goes on with the run.
    pub fn ring(&self) {
        (self.ring)(&self.run);
    }
}

/// PLUG POINT: what wakes a waiting durable run ([`crate::run`]) when its
/// time comes. A run waits when a tool answered that it does
/// ([`ToolOutput::waits`](crate::ToolOutput::waits)); the host reads what it
/// waits for, arms the waker with the time, and goes on with the run when
/// the [`Alarm`] rings. Something a run waits for that is not a time (an
/// event another program sends) reaches the host its own way.
///
/// haest-durable's `TimerWaker` keeps the alarms in the process (tokio
/// timers). A host whose runs outlive any one process (a queue, a cron, a
/// platform's own alarms) implements this over that. A process that starts
/// arms again what its runs still wait for: one whose time is past rings at
/// once.
///
/// # Examples
///
/// A waker that rings every alarm whose time is past when asked:
///
/// ```
/// use std::sync::Mutex;
///
/// use haest_core::run::{Alarm, RunKey, Waker, WakerRef};
///
/// #[derive(Default)]
/// struct Manual(Mutex<Vec<(u64, Alarm)>>);
///
/// impl Manual {
///     fn at(&self, now_ms: u64) {
///         let mut armed = self.0.lock().unwrap();
///         armed.retain(|(at, alarm)| if *at <= now_ms { alarm.ring(); false } else { true });
///     }
/// }
///
/// impl Waker for Manual {
///     fn arm(&self, at_ms: u64, alarm: Alarm) {
///         self.disarm(alarm.run());
///         self.0.lock().unwrap().push((at_ms, alarm));
///     }
///     fn disarm(&self, run: &RunKey) {
///         self.0.lock().unwrap().retain(|(_, a)| a.run() != run);
///     }
/// }
///
/// let waker = std::sync::Arc::new(Manual::default());
/// let handle = WakerRef::from(waker.clone());
/// let rung = std::sync::Arc::new(Mutex::new(0));
/// let count = rung.clone();
/// handle.arm(1_000, Alarm::new(RunKey::new("job"), move |_| *count.lock().unwrap() += 1));
/// waker.at(999);
/// assert_eq!(*rung.lock().unwrap(), 0);
/// waker.at(1_000);
/// assert_eq!(*rung.lock().unwrap(), 1);
/// ```
pub trait Waker: Send + Sync {
    /// Ring `alarm` once at `at_ms` (ms since the Unix epoch, the wall
    /// clock's); at once when that is past. Arming a run that is armed
    /// already replaces its alarm. A ring before `at_ms` is not lost:
    /// haest-runtime arms the run again, so a waker whose own clock runs
    /// ahead of the wall clock costs rings, not the wait.
    fn arm(&self, at_ms: u64, alarm: Alarm);
    /// `run`'s alarm is not wanted any more (it woke another way, or the
    /// conversation ends): it does not ring.
    fn disarm(&self, run: &RunKey);
}

crate::plug_ref! {
    /// A [`Waker`], shared: what a host arms its waiting runs' times on.
    /// Built from the waker itself, or from an `Arc` of one.
    pub struct WakerRef(dyn Waker);
}
