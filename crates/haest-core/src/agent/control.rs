//! [`AgentControl`]: steering and stopping a running turn from another task.

use std::{
    fmt,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};

use tokio_util::sync::CancellationToken;

/// Steer or stop a running turn from another task. Cheap to clone.
///
/// Get one from [`Agent::control`](crate::Agent::control); every clone drives the same agent.
///
/// # Examples
///
/// Input that arrives while a turn runs joins that turn at its next step
/// boundary; anything still queued when it ends is the caller's next turn.
///
/// ```
/// # #[cfg(feature = "testing")]
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_core::BoxError> {
/// # use haest_core::{Agent, AgentDeps, AgentOptions, SharedDeps, ShutWorkspace, Tools};
/// use haest_core::{LoopEvent, Message, testing::{ScriptedProvider, text_answer}};
///
/// let provider = ScriptedProvider::new([text_answer("one"), text_answer("two")]);
/// # let shared = SharedDeps::new(provider.resolver(), "/", ShutWorkspace);
/// # let deps = AgentDeps::new(shared, Tools::new(), "");
/// let mut agent = Agent::new(deps, AgentOptions::new("scripted:m"));
///
/// // Another task would hold this; here the sink steers once, mid-turn.
/// let control = agent.control();
/// let mut steered = false;
/// let mut sink = |ev: LoopEvent| {
///     if matches!(ev, LoopEvent::ModelStart { .. }) && !steered {
///         control.steer("also say two");
///         steered = true;
///     }
/// };
/// let end = agent.run("say one", &mut sink).await;
/// assert!(end.error.is_none(), "{end:?}");
///
/// // One turn, two model calls: the steering became a user message in between.
/// assert_eq!(provider.requests().len(), 2);
/// assert!(matches!(&agent.history()[2], Message::User(u) if u.content == "also say two"));
///
/// // What arrives after a turn's last step boundary waits for the caller.
/// while let Some(next) = agent.control().take_queued() {
///     let end = agent.run(&next, &mut Vec::<LoopEvent>::new()).await;
///     assert!(end.error.is_none(), "{end:?}");
/// }
/// # Ok(())
/// # }
/// # #[cfg(not(feature = "testing"))]
/// # fn main() {}
/// ```
#[derive(Clone)]
pub struct AgentControl {
    inner: Arc<ControlInner>,
}

#[derive(Default)]
struct ControlInner {
    queue: Mutex<Vec<String>>,
    cancel: Mutex<Option<CancellationToken>>,
    /// The running turn was interrupted ([`AgentControl::abort`]), not
    /// suspended: a durable run records that it ended.
    interrupted: AtomicBool,
}

/// Neither lock is held while anything but this file's own code runs, so a
/// poisoned one is a bug here.
impl ControlInner {
    fn queue(&self) -> MutexGuard<'_, Vec<String>> {
        self.queue
            .lock()
            .expect("agent control's queue lock poisoned")
    }

    fn cancel(&self) -> MutexGuard<'_, Option<CancellationToken>> {
        self.cancel
            .lock()
            .expect("agent control's turn lock poisoned")
    }
}

/// Whether a turn runs and how many inputs are queued; not their text.
impl fmt::Debug for AgentControl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentControl")
            .field("running", &self.running())
            .field("queued", &self.queued())
            .finish()
    }
}

impl AgentControl {
    /// A control for a new agent: nothing queued, no turn running.
    pub(super) fn new() -> Self {
        Self {
            inner: Arc::default(),
        }
    }

    /// Queue input for the running turn; it lands at the next step boundary.
    ///
    /// The boundary comes after the tool results of the current model call,
    /// or after an answer without tools, which then does not end the turn.
    /// Input queued while no turn runs waits for [`take_queued`](Self::take_queued)
    /// or the next turn's first boundary.
    pub fn steer(&self, text: impl Into<String>) {
        self.inner.queue().push(text.into());
    }

    /// The human's stop: cancel the running turn, if any. Between turns it
    /// stops nothing, and [`interrupted`](Self::interrupted) says it came
    /// until the next turn begins, so a host that runs several turns as one
    /// (a resumed turn, then the input the human typed) starts none after
    /// it.
    ///
    /// The turn's cancel token fires. The model call in flight ends (a
    /// provider ends its stream as aborted), a running tool sees it on
    /// [`ToolContext::cancel`](crate::ToolContext::cancel), every call not yet
    /// started is answered as interrupted, and the turn ends with
    /// [`StopReason::Aborted`](crate::StopReason::Aborted) instead of making another model call. Every
    /// tool call keeps its result, so the history can be sent again.
    ///
    /// A durable run ([`Agent::run_durable`](crate::Agent::run_durable))
    /// records that it ended, and a resume does not go on with it. A host
    /// that stops the turn to go on with it later calls
    /// [`suspend`](Self::suspend).
    pub fn abort(&self) {
        // Under the turn's lock: a turn that begins meanwhile either clears
        // the mark after it, or is the one this cancels.
        let cancel = self.inner.cancel();
        self.inner.interrupted.store(true, Ordering::SeqCst);
        if let Some(c) = cancel.as_ref() {
            c.cancel();
        }
    }

    /// EXPERIMENTAL: stop the running turn as [`abort`](Self::abort) does,
    /// to go on with it later: a durable run stays unfinished, as a kill
    /// leaves it (a call it kept from starting gets no result), and a
    /// resume goes on where it stopped. For a host that
    /// closes while a turn runs, not for the human's interrupt. Outside a
    /// durable run it is `abort`. Does nothing between turns.
    pub fn suspend(&self) {
        if let Some(c) = self.inner.cancel().as_ref() {
            c.cancel();
        }
    }

    /// Whether the human stopped ([`abort`](Self::abort)) the running turn,
    /// the last one that began, or the time since it returned; a suspended
    /// turn was not stopped so.
    ///
    /// It holds from the stop until the next turn begins, so a host reads it
    /// once a turn returned. A turn the human stopped as it ended keeps its
    /// own [`StopReason`](crate::StopReason) (its answer, a cap), which then
    /// does not say it was stopped: a host that would start another turn on
    /// its own after it (input the human sent while it ran) checks this
    /// first.
    pub fn interrupted(&self) -> bool {
        self.inner.interrupted.load(Ordering::SeqCst)
    }

    /// Whether a turn is running right now.
    pub fn running(&self) -> bool {
        self.inner.cancel().is_some()
    }

    /// How many inputs are queued ([`steer`](Self::steer)) and not yet read:
    /// what [`take_queued`](Self::take_queued) would take.
    pub fn queued(&self) -> usize {
        self.inner.queue().len()
    }

    /// Drain queued steering input, joined by blank lines; the caller runs it
    /// as the next turn. None when nothing is queued.
    pub fn take_queued(&self) -> Option<String> {
        let mut q = self.inner.queue();
        if q.is_empty() {
            return None;
        }
        Some(std::mem::take(&mut *q).join("\n\n"))
    }

    /// Take back the oldest input queued ([`steer`](Self::steer)) whose
    /// text is `text`: true when it was still queued, so no turn read it;
    /// false once a turn read it, or it was never steered. A host takes
    /// back input whose sender wants it back unread (the human stopped
    /// the turn it was steered into), and leaves the rest queued.
    pub fn withdraw(&self, text: &str) -> bool {
        let mut q = self.inner.queue();
        let at = q.iter().position(|queued| queued == text);
        at.map(|at| q.remove(at)).is_some()
    }

    /// Every input queued, for the loop to land as one user message: put
    /// back at the front of the queue as the inputs it was if it is
    /// dropped before it landed ([`Unread::landed`]).
    pub(crate) fn take_unread(&self) -> Option<Unread> {
        let parts = std::mem::take(&mut *self.inner.queue());
        (!parts.is_empty()).then(|| Unread {
            control: self.clone(),
            parts,
            landed: false,
        })
    }

    /// Mark a turn as running; Err when one already is.
    pub(crate) fn begin(&self) -> Result<CancellationToken, String> {
        let mut c = self.inner.cancel();
        if c.is_some() {
            return Err("a turn is already running; use steer()".into());
        }
        let token = CancellationToken::new();
        *c = Some(token.clone());
        self.inner.interrupted.store(false, Ordering::SeqCst);
        Ok(token)
    }

    pub(crate) fn end(&self) {
        *self.inner.cancel() = None;
    }
}

/// Steering taken from the queue ([`AgentControl::take_unread`]) and not
/// landed yet: a step the time cap dropped while it loaded the steering's
/// media leaves it queued, for the caller's next turn.
pub(crate) struct Unread {
    control: AgentControl,
    /// Each input as it was steered, so one that goes back can still be
    /// withdrawn on its own.
    parts: Vec<String>,
    landed: bool,
}

impl Unread {
    /// The inputs as one user message, joined by blank lines, as
    /// [`AgentControl::take_queued`] joins them.
    pub(crate) fn text(&self) -> String {
        self.parts.join("\n\n")
    }

    /// The steering is in history: nothing goes back.
    pub(crate) fn landed(mut self) {
        self.landed = true;
    }
}

impl Drop for Unread {
    fn drop(&mut self) {
        if !self.landed {
            let parts = std::mem::take(&mut self.parts);
            self.control.inner.queue().splice(0..0, parts);
        }
    }
}

/// Ends the running turn however `run` stops: returning, or its future dropped.
/// Anything still queued after the turn ended is a fresh turn for the caller.
pub(super) struct Running(pub(super) AgentControl);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.end();
    }
}

#[cfg(test)]
mod tests;
