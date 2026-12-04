//! [`FakeWallClock`]: the wall clock, set by hand.

use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

thread_local! {
    /// The clock [`now_ms`](crate::deps::now_ms) reads on this thread, once
    /// a test installs one.
    static INSTALLED: RefCell<Option<FakeWallClock>> = const { RefCell::new(None) };
}

/// The wall clock, faked. Once [`install`](Self::install)ed, haest's
/// [`now_ms`](crate::deps::now_ms) answers with it on this thread, in place
/// of the system clock, until the thread ends. Every wall-clock read in
/// haest goes through `now_ms` (the [`WallClock`](crate::deps::WallClock), a
/// durable wait's time, haest-durable's `TimerWaker`), so a test sets the
/// time itself: what it checks does not depend on how fast the machine
/// runs.
///
/// On this thread only: `#[tokio::test]`'s runtime has one thread and runs
/// every task there, but a multi-thread runtime's workers read the system
/// clock. A cheap `Clone`: every clone is the one clock, so a test keeps
/// one to set it while a fake of its own (a waker) holds another.
///
/// # Examples
///
/// ```
/// use haest_core::{now_ms, testing::FakeWallClock};
///
/// let wall = FakeWallClock::install(1_800_000_000_000);
/// assert_eq!(now_ms(), 1_800_000_000_000);
/// wall.set(1_800_000_002_000);
/// assert_eq!(now_ms(), 1_800_000_002_000);
/// wall.set(5);
/// assert_eq!(now_ms(), 5, "a wall clock may step back");
///
/// // Another thread reads the system clock.
/// let there = std::thread::spawn(now_ms).join().unwrap();
/// assert_ne!(there, 5);
/// ```
#[derive(Debug, Clone)]
pub struct FakeWallClock(Arc<AtomicU64>);

impl FakeWallClock {
    /// A clock at `at_ms` (milliseconds since the Unix epoch), which
    /// [`now_ms`](crate::deps::now_ms) reads on this thread from now on. It
    /// takes the place of one installed before.
    pub fn install(at_ms: u64) -> Self {
        let clock = Self(Arc::new(AtomicU64::new(at_ms)));
        INSTALLED.with_borrow_mut(|installed| *installed = Some(clock.clone()));
        clock
    }

    /// Sets it to `at_ms`, on or back.
    pub fn set(&self, at_ms: u64) {
        // One value that orders no other memory: Relaxed, here and in reads.
        self.0.store(at_ms, Ordering::Relaxed);
    }
}

/// The time by the clock installed on this thread, if one is. None as well
/// while the thread ends (a destructor's read), so `now_ms` never panics.
pub(crate) fn installed_now_ms() -> Option<u64> {
    INSTALLED
        .try_with(|installed| {
            (installed.borrow().as_ref()).map(|clock| clock.0.load(Ordering::Relaxed))
        })
        .ok()
        .flatten()
}
