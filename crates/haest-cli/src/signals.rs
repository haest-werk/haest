//! SIGTERM, SIGHUP and SIGQUIT, for every part of haest that changes
//! something a signal's end would leave changed (the terminal the pane set
//! up, say). Each signal still ends haest by that signal, as it always did,
//! once the tools haest runs are ended ([`end_tools`], first of all, so no
//! write the terminal holds up keeps one running) and then the steps
//! registered with [`on_end`] have run, the last registered first. A run
//! that starts no [`watch`] keeps the default handling. And the stop a key
//! asks for where the terminal does not send it ([`stop`]).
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

/// How long the tools and the steps have before haest ends without them: a
/// write the terminal holds up never keeps it from ending.
const GRACE: Duration = Duration::from_secs(1);

/// How long the tools haest runs have to end on SIGTERM before SIGKILL:
/// half of [`GRACE`], so the SIGKILL goes out within it, and the steps
/// after it still have the other half.
const TOOL_GRACE: Duration = Duration::from_millis(500);

/// Every tool haest runs ended (`haest::workspace::end_children`): SIGTERM,
/// [`TOOL_GRACE`], then SIGKILL. Each runs in a process group of its own,
/// which neither a signal to haest nor the terminal's hangup reaches, so
/// haest ends them on its way out. A durable run's detached jobs are not
/// among them: they run on for the turn's resume, until their lease runs
/// out (PLAN D47, D49). Every way out calls it: SIGTERM, SIGHUP and SIGQUIT
/// first of all, before any step ([`watch`]), the second Ctrl+C before its
/// `exit`, and `main`'s return or a panic through it ([`ToolsEnd`]).
pub(crate) fn end_tools() {
    haest::workspace::end_children(TOOL_GRACE);
}

/// [`end_tools`] once dropped. `main` holds it for its whole run, so its
/// return, and a panic that unwinds through it, end the tools while the
/// runtime's workers still reap them; it blocks only `main`'s own thread,
/// no worker. `exit` and a signal's end drop nothing: those call
/// [`end_tools`] themselves.
pub(crate) struct ToolsEnd;

impl Drop for ToolsEnd {
    fn drop(&mut self) {
        end_tools();
    }
}

/// What the steps registered so far.
static STEPS: Mutex<Steps> = Mutex::new(Steps(Vec::new()));

/// `step` runs when SIGTERM, SIGHUP or SIGQUIT ends haest, before it ends
/// and after the tools are ended, on a thread of its own. It stays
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

/// A signal's end: `tools` first ([`end_tools`]), outside the steps, so no
/// step's place in the order, and no write the terminal holds up in one,
/// keeps a tool running; then `steps`, the last registered first. A
/// `tools` that panics still lets them run.
fn end(tools: impl FnOnce(), steps: &Mutex<Steps>) {
    let _ = catch_unwind(AssertUnwindSafe(tools));
    steps.lock().unwrap_or_else(PoisonError::into_inner).run();
}

/// SIGTERM, SIGHUP and SIGQUIT watched from now on (once): each ends the
/// tools, then runs the steps ([`end`]), within [`GRACE`], and ends haest
/// by itself. [`on_end`] starts it; a run with no step to register (`haest
/// acp`) starts it here, so its tools end too.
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
                    let ending = tokio::task::spawn_blocking(|| end(end_tools, &STEPS));
                    let _ = tokio::time::timeout(GRACE, ending).await;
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
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };

    use super::{Steps, end};

    /// A signal's end ends the tools before any step runs, whenever the
    /// step was registered: a step the terminal holds up then cannot keep a
    /// tool running. Tools that panic still let the steps run.
    #[test]
    fn the_tools_end_before_every_step() {
        for tools_panic in [false, true] {
            let tools_ended = Arc::new(AtomicBool::new(false));
            let saw = Arc::new(Mutex::new(Vec::new()));
            let mut steps = Steps(Vec::new());
            for _ in 0..2 {
                let (tools_ended, saw) = (Arc::clone(&tools_ended), Arc::clone(&saw));
                steps.push(move || saw.lock().unwrap().push(tools_ended.load(Ordering::SeqCst)));
            }
            let ended = Arc::clone(&tools_ended);
            let tools = move || {
                ended.store(true, Ordering::SeqCst);
                assert!(!tools_panic, "on purpose: the tools' end fails");
            };
            end(tools, &Mutex::new(steps));
            assert_eq!(*saw.lock().unwrap(), [true, true], "panic: {tools_panic}");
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
