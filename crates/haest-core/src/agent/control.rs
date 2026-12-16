//! [`AgentControl`]: steering and stopping a running turn from another task.

use std::{
    fmt,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};

use tokio_util::sync::CancellationToken;

use self::queue::Queue;
pub use self::queue::SteerId;
pub(crate) use self::queue::Unread;
use super::{InputPart, TurnInput};

mod queue;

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
///     let end = agent.run(next, &mut Vec::<LoopEvent>::new()).await;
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
    queue: Mutex<Queue>,
    turn: Mutex<TurnState>,
    /// The person stopped ([`AgentControl::abort`]) the running turn, the
    /// busy period, or the time since: not a suspend. A durable run records
    /// that it ended. Written under `turn`'s lock.
    interrupted: AtomicBool,
}

/// Whether a turn runs, and how many busy periods are open.
#[derive(Default)]
struct TurnState {
    cancel: Option<CancellationToken>,
    busy: usize,
}

/// Neither lock is held while anything but this module's own code runs, so
/// a poisoned one is a bug here.
impl ControlInner {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue
            .lock()
            .expect("agent control's queue lock poisoned")
    }

    fn turn(&self) -> MutexGuard<'_, TurnState> {
        self.turn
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

    /// Queue input for the running turn; it lands at the next step boundary,
    /// as a user message of its own: a plain text as a sender's message,
    /// an [`InputPart::Note`] as haest's own note. Returns its receipt, for
    /// [`withdraw`](Self::withdraw) and [`is_queued`](Self::is_queued).
    ///
    /// The boundary comes after the tool results of the current model call,
    /// or after an answer that would end the turn, which then does not: an
    /// answer without tools. Every input queued by then lands there, in the
    /// order queued, each its own message. A turn
    /// the person stopped ([`abort`](Self::abort)) or that reached its time
    /// cap reads none. Input left queued, or queued while no turn runs,
    /// waits for [`take_queued`](Self::take_queued) or the next turn's first
    /// boundary.
    pub fn steer(&self, input: impl Into<InputPart>) -> SteerId {
        self.inner.queue().push(input.into())
    }

    /// The human's stop: cancel the running turn, if any. Between turns it
    /// stops nothing, and [`interrupted`](Self::interrupted) says it came
    /// until the next turn begins. Inside a busy period
    /// ([`busy`](Self::busy): a host that runs several turns as one, a
    /// resumed turn and then the input the human typed) it also stops
    /// every turn that begins in the period: each begins stopped.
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
        let turn = self.inner.turn();
        self.inner.interrupted.store(true, Ordering::SeqCst);
        if let Some(c) = turn.cancel.as_ref() {
            c.cancel();
        }
    }

    /// EXPERIMENTAL: stop the running turn as [`abort`](Self::abort) does,
    /// to go on with it later: a durable run stays unfinished, as a kill
    /// leaves it (a call it kept from starting gets no result), and a
    /// resume goes on where it stopped. For a host that closes while a turn
    /// runs, not for the human's interrupt, and not the person's stop:
    /// [`interrupted`](Self::interrupted) stays false, and a busy period
    /// ([`busy`](Self::busy)) goes on with its later turns. Wherever the
    /// stopped step still reaches a boundary (its calls answered, a
    /// text-only answer), steering queued by then lands there, in a
    /// durable run too; after `abort` it stays queued. Does nothing between
    /// turns.
    pub fn suspend(&self) {
        if let Some(c) = self.inner.turn().cancel.as_ref() {
            c.cancel();
        }
    }

    /// Open a busy period: the turns a host runs from here until the
    /// returned guard is dropped are one piece of work for the human (a
    /// resumed turn, then the input they typed). A stop
    /// ([`abort`](Self::abort)) anywhere in it, a gap between its turns
    /// included, stops the rest: every turn that begins after it begins
    /// stopped, and [`interrupted`](Self::interrupted) holds until the
    /// period ends. Opening one clears an earlier stop; a period opened
    /// inside another is part of it.
    ///
    /// A turn that begins stopped ends
    /// [`StopReason::Aborted`](crate::StopReason::Aborted). A fresh one
    /// ([`Agent::run`](crate::Agent::run), or
    /// [`Agent::run_durable`](crate::Agent::run_durable) on a key with no
    /// run) reads nothing: nothing in history, its input unread
    /// ([`TurnOutcome::input_unread`](crate::TurnOutcome::input_unread)). A
    /// stored run that never ended
    /// ([`Agent::resume_durable`](crate::Agent::resume_durable), or
    /// `run_durable` on its key) is the human's stopped turn: it restores
    /// its messages, its open calls are answered as interrupted, and its end
    /// is recorded, so a resume no longer goes on with it.
    pub fn busy(&self) -> Busy {
        let mut turn = self.inner.turn();
        if turn.busy == 0 {
            self.inner.interrupted.store(false, Ordering::SeqCst);
        }
        turn.busy += 1;
        Busy {
            control: self.clone(),
        }
    }

    /// Whether the human stopped ([`abort`](Self::abort)) the running turn,
    /// the last one that began, the busy period, or the time since; a
    /// suspended turn was not stopped so.
    ///
    /// It holds from the stop until the next turn begins outside a busy
    /// period, or the next period opens, so a host reads it once a turn
    /// returned. A turn the human stopped as it ended keeps its own
    /// [`StopReason`](crate::StopReason) (its answer, a cap), which then
    /// does not say it was stopped: a host that would start another turn on
    /// its own after it (input the human sent while it ran) checks this
    /// first.
    pub fn interrupted(&self) -> bool {
        self.inner.interrupted.load(Ordering::SeqCst)
    }

    /// Whether a turn is running right now.
    pub fn running(&self) -> bool {
        self.inner.turn().cancel.is_some()
    }

    /// How many senders' inputs are queued ([`steer`](Self::steer)) and not
    /// yet read: the [`InputPart::Message`]s
    /// [`take_queued`](Self::take_queued) would take. haest's notes about
    /// them ([`InputPart::Note`]) wait with them, uncounted.
    pub fn queued(&self) -> usize {
        self.inner.queue().len()
    }

    /// The texts of the senders' inputs queued ([`steer`](Self::steer))
    /// and not yet read, oldest first: what a host lists as waiting to be
    /// read, haest's notes left out. An input the loop took and has not
    /// landed yet is not among them (it is out of the queue until it lands
    /// or goes back).
    pub fn queued_texts(&self) -> Vec<String> {
        self.inner.queue().texts()
    }

    /// Drain queued steering input as one turn's input, each input its own
    /// part, in the order queued; the caller runs it as the next turn
    /// ([`Agent::run`](crate::Agent::run)). None when nothing is queued.
    pub fn take_queued(&self) -> Option<TurnInput> {
        self.inner.queue().take_all()
    }

    /// Take back the input `id` names ([`steer`](Self::steer)'s receipt):
    /// the input when it was still queued, so no turn read it; None once a
    /// turn read it, or a host took it ([`take_queued`](Self::take_queued)).
    /// A host takes back input whose sender wants it back unread (the human
    /// stopped the turn it was steered into), or to run it as a turn of its
    /// own, and leaves the rest queued.
    ///
    /// Steering a turn is landing is out of the queue until it lands or
    /// goes back, so a host asks once the turn returned: then each input is
    /// either read or queued.
    pub fn withdraw(&self, id: SteerId) -> Option<InputPart> {
        self.inner.queue().remove(id)
    }

    /// Whether the input `id` names is still queued: no turn read it, and
    /// no host took it. Asked once a turn returned, as
    /// [`withdraw`](Self::withdraw) is.
    pub fn is_queued(&self, id: SteerId) -> bool {
        self.inner.queue().contains(id)
    }

    /// Every input queued, for the loop to land, each as a user message of
    /// its own: put back at the front of the queue as the inputs it was if
    /// it is dropped before it landed ([`Unread::landed`]).
    pub(crate) fn take_unread(&self) -> Option<Unread> {
        self.inner.queue().take_unread(self)
    }

    /// Mark a turn as running; Err when one already is. A turn that begins
    /// in a busy period the person stopped begins stopped: its token is
    /// cancelled already.
    pub(crate) fn begin(&self) -> Result<CancellationToken, String> {
        let mut turn = self.inner.turn();
        if turn.cancel.is_some() {
            return Err("a turn is already running; use steer()".into());
        }
        let token = CancellationToken::new();
        if turn.busy == 0 {
            self.inner.interrupted.store(false, Ordering::SeqCst);
        } else if self.interrupted() {
            token.cancel();
        }
        turn.cancel = Some(token.clone());
        Ok(token)
    }

    pub(crate) fn end(&self) {
        self.inner.turn().cancel = None;
    }
}

/// A busy period ([`AgentControl::busy`]), open until this is dropped.
#[must_use = "the busy period ends when this is dropped"]
#[derive(Debug)]
pub struct Busy {
    control: AgentControl,
}

impl Drop for Busy {
    fn drop(&mut self) {
        let mut turn = self.control.inner.turn();
        turn.busy = turn.busy.saturating_sub(1);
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
