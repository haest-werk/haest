//! One run on haest's JavaScript engine ([`crate::engine`]: QuickJS, native,
//! via `rquickjs`) on a thread of its own, one per run. Two entry points share
//! it -- the Code tool ([`crate::code`], the body of an async function that
//! may `return`) and the sandbox `js` command ([`crate::sandbox_js`], an ES
//! module file with imports). haest-bridges' mod files run on the same engine
//! with a protocol of their own.
//!
//! Why a thread: a CPU-bound guest blocks the thread it runs on, so on the async
//! runtime neither the human's interrupt nor a timer could reach it. On a thread
//! of its own the stop flag ends it within one interrupt poll, its output kept,
//! and the runtime stays live.
//!
//! STOPPING, two steps: set the stop flag and send `Stop` (cooperative -- the run
//! returns normally, logs included); no answer within [`STOP_GRACE`] -> the run is
//! abandoned (whatever it printed is lost, and the result says so with `killed`).
//! A thread cannot be killed from outside; an abandoned one keeps its stop flag
//! set and ends at its next interrupt poll. At most [`MAX_ENGINES`] runs at once.
//!
//! The guest reaches nothing of its own: what it can do is exactly the
//! [`VmSpec`] -- JSON values, a prelude, async functions answered here, module
//! sources. Every run also gets `console` (into the [`VmRun`]'s logs) and a
//! pure posix `path` helper the prelude can build on; nothing else: no file
//! system, network, timer or process.
//!
//! Start from [`run_in_vm`]; the spec's [`VmCaps`] bound a run and
//! [`VmRun`] is how it ended.

mod engine;
mod parts;
mod path;
mod setup;
mod spec;
mod supervise;
#[cfg(test)]
mod tests;
mod thread;
mod types;

use std::{
    borrow::Cow,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use tokio::{
    sync::{Semaphore, SemaphorePermit, TryAcquireError},
    time::{Instant, sleep_until},
};
use tokio_util::sync::CancellationToken;

pub use spec::VmSpec;
pub use types::{VmBeat, VmCaps, VmRun, VmStop};

#[cfg(test)]
use spec::NativeFn;
pub(crate) use spec::SyncFn;

use parts::later;
use thread::spawn_engine;
use types::VmJob;

/// The default memory limit of a run's engine, 64 MiB (the Code tool's and
/// the sandbox `js` command's).
pub const VM_MEMORY_BYTES: usize = 64 * 1024 * 1024;
/// The most runs at once in this process (4); [`run_in_vm`] waits for a free
/// one, no longer than the run's deadline.
pub const MAX_ENGINES: usize = 4;
/// How long a run asked to stop has before it is abandoned and reported
/// [`killed`](VmRun::killed).
pub const STOP_GRACE: Duration = Duration::from_millis(500);

/// The process's engines, [`PROCESS_ENGINES`] of them: at most that many
/// runs at once, the rest waiting their turn (or their abort, or their
/// deadline).
static ENGINES: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(PROCESS_ENGINES));

/// The process pool's size: [`MAX_ENGINES`], more in this crate's unit
/// tests. Those run side by side in one process and would hold each
/// other's engines, and a run waits for one no longer than its deadline,
/// so a test with a short deadline failed for want of an engine another
/// test held. They get room; the tests of the wait itself (`vm::tests`)
/// hand `run_with_slots` a pool of `MAX_ENGINES` of their own.
const PROCESS_ENGINES: usize = if cfg!(test) { 64 } else { MAX_ENGINES };

/// Runs `code` against `spec` on an engine thread of its own and waits for it
/// to end. Never fails: every way a run can end is a [`VmRun`].
///
/// The run ends when the code has settled AND every native function call it
/// started has answered -- a call nobody awaited still finishes -- or when
/// it is stopped. Code that awaits a promise nothing can settle ends at once
/// with an error saying so.
///
/// The spec's [caps](VmSpec::with_caps) bound it: time, memory, output.
/// Its time counts from the call: the wait for one of the [`MAX_ENGINES`]
/// engines is part of it, and a run that finds none free before its
/// deadline fails without running, saying why.
///
/// `cancel` is the human's interrupt: it stops the run, even a CPU loop,
/// within one interrupt poll, and what it printed is kept
/// ([`VmStop::Interrupted`]). A run that does not stop within [`STOP_GRACE`]
/// is abandoned ([`VmRun::killed`]). Cancelled while waiting for one of the
/// [`MAX_ENGINES`] slots, it returns at once, stopped. Dropping the returned
/// future stops the run too.
///
/// `on_beat` hears, about once a second and on the task awaiting this call,
/// how a long run is doing; `|_| {}` when nobody listens.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
///
/// use haest_code::{VmCaps, VmSpec, run_in_vm};
/// use tokio_util::sync::CancellationToken;
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), haest_core::error::BoxError> {
/// // One native function: the guest's `shout(text)` resolves to the text in capitals.
/// let caps = VmCaps::default()
///     .with_timeout(Duration::from_secs(5))
///     .with_memory_bytes(16 << 20)
///     .with_max_log_chars(10_000);
/// let spec = VmSpec::new()
///     .with_native_fn("shout", |args| async move {
///         let text = args.first().cloned().unwrap_or_default();
///         Ok(text.to_uppercase())
///     })
///     .with_value("WHO", "haest")
///     .with_caps(caps);
///
/// let code = "console.log('working'); return { said: await shout('hi ' + WHO) }";
/// let run = run_in_vm(code, &spec, &CancellationToken::new(), |_| {}).await;
///
/// assert_eq!(run.error, None);
/// assert_eq!(run.stdout, "working\n");
/// let value: serde_json::Value = serde_json::from_str(run.value.as_deref().ok_or("no value")?)?;
/// assert_eq!(value["said"], "HI HAEST");
/// # Ok(())
/// # }
/// ```
pub async fn run_in_vm(
    code: &str,
    spec: &VmSpec,
    cancel: &CancellationToken,
    on_beat: impl Fn(VmBeat) + Send + Sync,
) -> VmRun {
    run_with_slots(&ENGINES, code, spec, cancel, &on_beat).await
}

/// A dropped run future stops its engine too.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// What a run says when the pool is gone (the process is ending).
const POOL_CLOSED: &str = "haest's JS engine pool is closed";

/// What a run that found no engine free before its deadline says: the
/// engines are held by programs still running, a program that waits for
/// its subagents holding its own all the while.
fn no_engine_free() -> String {
    format!(
        "no JavaScript engine came free before the deadline: all {MAX_ENGINES} are held by programs still running, some perhaps waiting for their subagents. Try again once one has ended, or do this without Code"
    )
}

/// One of `slots` for a run of `spec`, waited for no longer than the run's
/// deadline: the spec the run then gets, its deadline less the wait. Err:
/// how the run ended without one (interrupted, its deadline, the pool
/// closed).
async fn engine_slot<'a>(
    slots: &'a Semaphore,
    spec: &'a VmSpec,
    cancel: &CancellationToken,
) -> Result<(SemaphorePermit<'a>, Cow<'a, VmSpec>), VmRun> {
    match slots.try_acquire() {
        Ok(slot) => return Ok((slot, Cow::Borrowed(spec))),
        Err(TryAcquireError::Closed) => return Err(VmRun::failed(POOL_CLOSED)),
        Err(TryAcquireError::NoPermits) => {}
    }
    let asked = Instant::now();
    let slot = tokio::select! {
        biased;
        slot = slots.acquire() => match slot {
            Ok(slot) => slot,
            Err(_) => return Err(VmRun::failed(POOL_CLOSED)),
        },
        () = cancel.cancelled() => return Err(VmRun::stopped(VmStop::Interrupted)),
        () = sleep_until(later(asked, spec.caps.timeout)) => {
            return Err(VmRun::failed(no_engine_free()));
        }
    };
    let left = spec.caps.timeout.saturating_sub(asked.elapsed());
    let spec = spec.clone().with_caps(spec.caps.with_timeout(left));
    Ok((slot, Cow::Owned(spec)))
}

pub(crate) async fn run_with_slots(
    slots: &Semaphore,
    code: &str,
    spec: &VmSpec,
    cancel: &CancellationToken,
    on_beat: &(dyn Fn(VmBeat) + Send + Sync),
) -> VmRun {
    let (_slot, spec) = match engine_slot(slots, spec, cancel).await {
        Ok(got) => got,
        Err(ended) => return ended,
    };
    let spec = spec.as_ref();
    let stop = Arc::new(AtomicBool::new(false));
    let _stop_on_drop = StopOnDrop(stop.clone());
    let job = VmJob {
        code: code.to_string(),
        prelude: spec.prelude.clone(),
        values: spec.values.clone(),
        async_names: spec.native_fns.keys().cloned().collect(),
        sync_fns: spec.sync_fns.clone(),
        modules: spec.modules.clone(),
        filename: spec.filename.clone().unwrap_or_else(|| "code.js".into()),
        caps: spec.caps,
        stop: stop.clone(),
    };
    match spawn_engine(job) {
        Ok(engine) => supervise::supervise(engine, spec, stop, cancel, on_beat).await,
        Err(e) => VmRun::failed(format!("haest's JS engine could not start: {e}")),
    }
}
