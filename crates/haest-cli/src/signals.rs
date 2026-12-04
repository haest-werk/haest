//! SIGTERM, SIGHUP and SIGQUIT, for every part of haest that changes
//! something a signal's end would leave changed (the terminal the pane set
//! up, say). Each signal still ends haest by that signal, as it always did,
//! once the processes haest runs (its tools and MCP servers) are ended
//! ([`end_children`], first of all, so no write the terminal holds up keeps
//! one running) and then the steps registered with [`on_end`] have run, the
//! last registered first. A run that starts no [`watch`] keeps the default
//! handling. And the signal a key asks for where the terminal does not
//! send it, haest having read the key ([`to_group`]).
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

/// How long the children and the steps have before haest ends without
/// them: a write the terminal holds up never keeps it from ending.
const GRACE: Duration = Duration::from_secs(1);

/// How long the processes haest runs have to end before SIGKILL: half of
/// [`GRACE`], so the SIGKILL goes out within it, and the steps after it
/// still have the other half.
const CHILD_GRACE: Duration = Duration::from_millis(500);

/// Every process haest runs ended (`haest::core::children::end_children`):
/// a tool gets SIGTERM, an MCP server its stdin closed and SIGTERM at half
/// of [`CHILD_GRACE`] if it runs on (MCP's stdio shutdown), then SIGKILL.
/// Each runs in a process group of its own, which neither a signal to haest
/// nor the terminal's keys reach, so haest ends them on its way out. A
/// durable run's detached jobs are not among them: they run on for the
/// turn's resume, until their lease runs out (PLAN D47, D49). Every way out
/// calls it: SIGTERM, SIGHUP and SIGQUIT first of all, before any step
/// ([`watch`]), the second Ctrl+C before its `exit`, and `main`'s return or
/// a panic through it ([`ChildrenEnd`]).
pub(crate) fn end_children() {
    haest::core::children::end_children(CHILD_GRACE);
}

/// [`end_children`] once dropped. `main` holds it for its whole run, so its
/// return, and a panic that unwinds through it, end the children while the
/// runtime's workers still reap them; it blocks only `main`'s own thread,
/// no worker. `exit` and a signal's end drop nothing: those call
/// [`end_children`] themselves.
pub(crate) struct ChildrenEnd;

impl Drop for ChildrenEnd {
    fn drop(&mut self) {
        end_children();
    }
}

/// What the steps registered so far.
static STEPS: Mutex<Steps> = Mutex::new(Steps(Vec::new()));

/// `step` runs when SIGTERM, SIGHUP or SIGQUIT ends haest, before it ends
/// and after the children are ended, on a thread of its own. It stays
/// registered: one that has nothing to put back (the pane already left)
/// does nothing.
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

/// A signal's end: `children` first ([`end_children`]), outside the steps,
/// so no step's place in the order, and no write the terminal holds up in
/// one, keeps a tool or a server running; then `steps`, the last registered
/// first. A `children` that panics still lets them run.
fn end(children: impl FnOnce(), steps: &Mutex<Steps>) {
    let _ = catch_unwind(AssertUnwindSafe(children));
    steps.lock().unwrap_or_else(PoisonError::into_inner).run();
}

/// SIGTERM, SIGHUP and SIGQUIT watched from now on (once): each ends the
/// children, then runs the steps ([`end`]), within [`GRACE`], and ends
/// haest by itself. [`on_end`] starts it; a run with no step to register
/// (`haest acp`) starts it here, so its tools and MCP servers end too.
///
/// # Panics
///
/// Called outside the tokio runtime.
pub(crate) fn watch() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        for sig in ENDING {
            // Not watched: it ends haest the default way, as before.
            let Ok(mut caught) = signal(SignalKind::from_raw(sig)) else {
                continue;
            };
            tokio::spawn(async move {
                if caught.recv().await.is_some() {
                    let ending = tokio::task::spawn_blocking(|| end(end_children, &STEPS));
                    let _ = tokio::time::timeout(GRACE, ending).await;
                    end_by(sig);
                }
            });
        }
    });
}

/// `sig` to haest's process group, as the terminal sends the signal a key
/// asks for there, where haest read the key itself: Ctrl+Z in the pane
/// (SIGTSTP, as it stops haest in line mode and rustyline's own Ctrl+Z, so
/// the shell sees its job stop), or a key typed while the terminal was
/// queried its background. SIGTSTP returns once haest goes on (SIGCONT),
/// or at once where nothing stops it (an orphaned group ignores it).
pub(crate) fn to_group(sig: libc::c_int) {
    #[expect(unsafe_code, reason = "kill(2): a signal to this process group")]
    // SAFETY: no memory is passed; 0 is this process's group.
    unsafe {
        libc::kill(0, sig);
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
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };

    use super::{Steps, end};

    /// A signal's end ends the children before any step runs, whenever the
    /// step was registered: a step the terminal holds up then cannot keep a
    /// tool or a server running. Children whose end panics still let the
    /// steps run.
    #[test]
    fn the_children_end_before_every_step() {
        for children_panic in [false, true] {
            let children_ended = Arc::new(AtomicBool::new(false));
            let saw = Arc::new(Mutex::new(Vec::new()));
            let mut steps = Steps(Vec::new());
            for _ in 0..2 {
                let (ended, saw) = (Arc::clone(&children_ended), Arc::clone(&saw));
                steps.push(move || saw.lock().unwrap().push(ended.load(Ordering::SeqCst)));
            }
            let ended = Arc::clone(&children_ended);
            let children = move || {
                ended.store(true, Ordering::SeqCst);
                assert!(!children_panic, "on purpose: the children's end fails");
            };
            end(children, &Mutex::new(steps));
            assert_eq!(
                *saw.lock().unwrap(),
                [true, true],
                "panic: {children_panic}"
            );
        }
    }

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
