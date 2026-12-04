//! SIGTERM, SIGHUP and SIGQUIT, for every part of haest that changes
//! something a signal's end would leave changed (the terminal the pane set
//! up, say). Each signal still ends haest by that signal, as it always did,
//! after the steps registered with [`on_end`] have run, the last registered
//! first. A run that registers none keeps the default handling. And the
//! stop a key asks for where the terminal does not send it ([`stop`]).
//!
//! Not for a background session's own process: it stops on SIGTERM and
//! ignores SIGHUP itself (`daemon/host.rs`).

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, Once, PoisonError},
    time::Duration,
};

use tokio::signal::unix::{SignalKind, signal};

/// The signals watched.
const ENDING: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT];

/// How long the steps have before haest ends without them: a write the
/// terminal holds up never keeps it from ending.
const GRACE: Duration = Duration::from_secs(1);

/// What the steps registered so far.
static STEPS: Mutex<Steps> = Mutex::new(Steps(Vec::new()));

/// `step` runs when SIGTERM, SIGHUP or SIGQUIT ends haest, before it ends,
/// on a thread of its own. It stays registered: one that has nothing to put
/// back (the pane already left) does nothing.
///
/// # Panics
///
/// Called outside the tokio runtime (the first call starts the watch).
pub(crate) fn on_end(step: impl Fn() + Send + Sync + 'static) {
    watch();
    STEPS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(step);
}

/// The steps, in the order registered.
struct Steps(Vec<Box<dyn Fn() + Send + Sync>>);

impl Steps {
    fn push(&mut self, step: impl Fn() + Send + Sync + 'static) {
        self.0.push(Box::new(step));
    }

    /// Each step, the last registered first; one that panics stops none
    /// after it.
    fn run(&self) {
        for step in self.0.iter().rev() {
            let _ = catch_unwind(AssertUnwindSafe(step));
        }
    }
}

/// The signals watched from now on, once.
fn watch() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        for sig in ENDING {
            // Not watched: it ends haest the default way, as before.
            let Ok(mut caught) = signal(SignalKind::from_raw(sig)) else {
                continue;
            };
            tokio::spawn(async move {
                if caught.recv().await.is_some() {
                    let steps = tokio::task::spawn_blocking(|| {
                        STEPS.lock().unwrap_or_else(PoisonError::into_inner).run();
                    });
                    let _ = tokio::time::timeout(GRACE, steps).await;
                    end_by(sig);
                }
            });
        }
    });
}

/// haest stops as Ctrl+Z stops it in line mode: SIGTSTP to its process
/// group, as the terminal sends it there (and rustyline's own Ctrl+Z), so
/// the shell sees its job stop. Returns once haest goes on (SIGCONT), or
/// at once where nothing stops it (an orphaned group ignores SIGTSTP).
pub(crate) fn stop() {
    #[expect(unsafe_code, reason = "kill(2): SIGTSTP to this process group")]
    // SAFETY: no memory is passed; 0 is this process's group.
    unsafe {
        libc::kill(0, libc::SIGTSTP);
    }
}

/// haest ends by `sig`, its default action, as if never caught: the shell
/// and a supervisor see the signal that ended it.
#[expect(
    clippy::exit,
    reason = "the shell's 128 + sig, should the signal not end haest"
)]
#[expect(
    unsafe_code,
    reason = "signal(3) and raise(3): the default action of a caught signal"
)]
fn end_by(sig: libc::c_int) {
    // SAFETY: no memory is passed; SIG_DFL is a valid action for each of
    // the signals watched.
    unsafe { libc::signal(sig, libc::SIG_DFL) };
    // SAFETY: no memory is passed; raise delivers the signal to this thread
    // before it returns.
    unsafe { libc::raise(sig) };
    std::process::exit(128 + sig);
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::Steps;

    /// The steps run the last registered first, as what was set up last is
    /// put back first; one that panics keeps none after it from running.
    #[test]
    fn the_last_step_runs_first_and_a_panicking_one_stops_none() {
        let ran = Arc::new(Mutex::new(Vec::new()));
        let mut steps = Steps(Vec::new());
        for n in 1..=3 {
            let ran = Arc::clone(&ran);
            steps.push(move || {
                assert_ne!(n, 2, "on purpose: step 2 fails");
                ran.lock().unwrap().push(n);
            });
        }
        steps.run();
        assert_eq!(*ran.lock().unwrap(), [3, 1]);
    }
}
