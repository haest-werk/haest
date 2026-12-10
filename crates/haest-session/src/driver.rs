//! The session driver: owns the [`Driven`] on its own task, runs one turn at
//! a time, makes changes between turns, and decides what runs next.

mod change;
mod give_back;
mod idle;
mod next;
mod settle;
mod sink;
mod steering;
mod turn;

use std::{collections::VecDeque, panic::AssertUnwindSafe, time::Duration};

use futures::FutureExt as _;
use haest_core::{AgentControl, TurnOutcome};
use haest_wire::{Outbound, Path, Snapshot, State};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use self::next::{Leftover, Next};
use crate::{BoxFuture, Control, Driven, DrivenStatus, History, Hub, Input, SessionError};

/// How often the driver looks again while work it waits for is still out
/// (a background subagent's answer) and someone waits for it to settle.
const SETTLE_POLL: Duration = Duration::from_millis(250);

/// Work a host runs on the conversation between turns.
pub(crate) type Job<D> = Box<dyn for<'a> FnOnce(&'a mut D) -> BoxFuture<'a, ()> + Send>;

/// Where a turn's outcome goes, for the one who sent its input.
pub(crate) type Waiter = oneshot::Sender<Result<TurnOutcome, SessionError>>;

/// What a handle asks of the driver.
pub(crate) enum Command<D> {
    Submit {
        input: Input,
        done: Option<Waiter>,
    },
    Control {
        control: Control,
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    Snapshot(oneshot::Sender<Snapshot>),
    History(oneshot::Sender<History>),
    Inventory(oneshot::Sender<haest_wire::Inventory>),
    With(Job<D>),
    Hold(oneshot::Sender<()>),
    Release,
    Idle(oneshot::Sender<()>),
    Settled(oneshot::Sender<()>),
    Close(oneshot::Sender<()>),
}

pub(crate) struct Driver<D> {
    driven: D,
    hub: Hub,
    rx: mpsc::UnboundedReceiver<Command<D>>,
    /// Cancelled as the session begins to end, before the conversation's
    /// own close: what the handles run off the driver (a side question)
    /// gives up then.
    ending: CancellationToken,
    /// Every handle is gone: nothing more can arrive.
    orphaned: bool,
    /// A close was asked: a host's job that has not started never will.
    closing: bool,
    /// Inputs that wait for a turn of their own.
    queue: VecDeque<(Input, Vec<Waiter>)>,
    /// Requests that wait for the running turn to end.
    deferred: VecDeque<Command<D>>,
    leftover: Option<Leftover>,
    /// The person stopped the running turn ([`Control::Interrupt`]): what
    /// of theirs it had not read is given back, and what they send from
    /// then on waits for a turn of its own.
    stopped: bool,
    /// Holds taken: no turn starts while any is.
    holds: usize,
    /// What waits inside the conversation ([`Inside`]) when it was last
    /// asked: what a snapshot counts while a turn, a host's job or an idle
    /// tick has the conversation.
    inside: Inside,
    /// What the conversation said about itself after the last change.
    status: DrivenStatus,
    idle: Vec<oneshot::Sender<()>>,
    settled: Vec<oneshot::Sender<()>>,
}

/// A turn's input, and how it runs.
pub(super) enum TurnInput {
    /// A person's text as they sent it: through the [`Driven::rewriter`],
    /// then [`Driven::human_turn`].
    Human(String),
    /// A person's text the rewriter already ran on (steered into the last
    /// turn and left unread, with what arrived since): [`Driven::human_turn`].
    HumanRewritten(String),
    /// Ready as it is (through the gate already): [`Driven::run`].
    Ready(String),
}

/// Whether the driver goes on after a request.
enum Flow {
    Go,
    Stop(Option<oneshot::Sender<()>>),
}

impl<D: Driven> Driver<D> {
    pub(crate) fn new(
        driven: D,
        hub: Hub,
        rx: mpsc::UnboundedReceiver<Command<D>>,
        ending: CancellationToken,
    ) -> Self {
        let status = driven.status();
        let inside = Inside::of(&driven);
        Self {
            driven,
            hub,
            rx,
            ending,
            orphaned: false,
            closing: false,
            queue: VecDeque::new(),
            deferred: VecDeque::new(),
            leftover: None,
            stopped: false,
            holds: 0,
            inside,
            status,
            idle: Vec::new(),
            settled: Vec::new(),
        }
    }

    /// The driver's life, then its end. Code on this task that panics (a
    /// host's `with` job, a [`Driven`] method, the rewriter) ends it as a
    /// close does: what waits is refused, [`Driven::close`] gets its chance
    /// to stop what the conversation started and save, the stream ends, the
    /// requests still on their way are let go of; then the panic goes on.
    /// The stream ends and the requests are let go of however the task ends,
    /// a panic in `Driven::close` itself included.
    pub(crate) async fn run(mut self) {
        let _ends = EndsTheStream(self.hub.clone());
        // However the task ends, a dropped one's included.
        let _ending = self.ending.clone().drop_guard();
        let (reply, panicked) = match AssertUnwindSafe(self.serve()).catch_unwind().await {
            Ok(reply) => (reply, None),
            Err(panic) => (None, Some(panic)),
        };
        let finished = AssertUnwindSafe(self.finish(reply)).catch_unwind().await;
        self.let_go().await;
        if let Some(panic) = panicked.or(finished.err()) {
            std::panic::resume_unwind(panic);
        }
    }

    /// Every request still on its way here is let go of, so its caller
    /// reads Closed: the channel is closed, so no more come, then read to
    /// its end. Dropping the channel is not enough: tokio's keeps a message
    /// whose send raced the drop until every sender is gone, and its caller
    /// waits for good. Read after the close, it returns None only once every
    /// send that began before the close has landed.
    async fn let_go(&mut self) {
        self.rx.close();
        while self.rx.recv().await.is_some() {}
    }

    /// Requests between turns, turns when there is one to run, and a wait
    /// for the next request, arrival or idle tick, until a close (whose
    /// reply it returns) or every handle is gone.
    async fn serve(&mut self) -> Option<oneshot::Sender<()>> {
        self.publish_status(State::Idle);
        loop {
            // Every request already sent is read before a turn is claimed,
            // in the order sent: a stop sent before the next turn began
            // finds what it gives back still waiting, never that turn.
            while !self.orphaned
                && let Ok(cmd) = self.rx.try_recv()
            {
                self.deferred.push_back(cmd);
            }
            while let Some(cmd) = self.deferred.pop_front() {
                if let Flow::Stop(reply) = self.between(cmd).await {
                    return reply;
                }
            }
            if self.orphaned {
                return None;
            }
            if self.holds == 0
                && let Some(next) = self.next_turn()
            {
                self.turn(next).await;
                continue;
            }
            wake(&mut self.idle);
            if !self.driven.expecting() {
                wake(&mut self.settled);
            }
            let poll = !self.settled.is_empty();
            let free = self.holds == 0;
            // A hold keeps turns out, not ticks: a terminal holds the
            // session the whole time its prompt waits for the human.
            let tick = self.driven.next_idle_tick();
            let mut tick_due = false;
            let driven = &mut self.driven;
            tokio::select! {
                cmd = self.rx.recv() => match cmd {
                    Some(cmd) => self.deferred.push_back(cmd),
                    None => self.orphaned = true,
                },
                // In a block, so `arrival` is called only when the branch is
                // polled: `select!` evaluates a disabled branch's expression.
                () = async { driven.arrival().await }, if free => {}
                () = tokio::time::sleep(SETTLE_POLL), if poll => {}
                () = tokio::time::sleep(tick.unwrap_or_default()), if tick.is_some() => {
                    tick_due = true;
                }
            }
            if tick_due {
                self.idle_tick().await;
            }
        }
    }

    /// One request, between turns.
    async fn between(&mut self, cmd: Command<D>) -> Flow {
        match cmd {
            Command::Submit { input, done } => {
                self.queue.push_back((input, done.into_iter().collect()));
                if self.holds > 0 {
                    self.publish_status(State::Idle);
                }
            }
            Command::Control { control, reply } => {
                let stop = matches!(control, Control::Interrupt);
                let done = self.change(control).await;
                if stop {
                    self.stop_between();
                }
                // The status frame saying what changed goes out first.
                self.refresh();
                let _ = reply.send(done);
            }
            Command::Snapshot(tx) => {
                // A change nothing published yet (spend from a background
                // subagent) goes out first, so every peer hears of it.
                self.refresh();
                let _ = tx.send(self.snapshot(State::Idle));
            }
            Command::History(tx) => {
                let seq = self.hub.last_seq();
                let messages = self.driven.history();
                let numbers = self.driven.numbers_of(&messages);
                let _ = tx.send(History::new(seq, messages).with_numbers(numbers));
            }
            Command::Inventory(tx) => {
                let _ = tx.send(self.driven.inventory());
            }
            // After a close was asked it is dropped unstarted, and its
            // caller reads Closed: the close comes first.
            Command::With(job) if !self.closing => {
                self.job(job).await;
                self.refresh();
            }
            Command::With(_) => {}
            Command::Hold(tx) => {
                self.holds += 1;
                let _ = tx.send(());
            }
            Command::Release => self.holds = self.holds.saturating_sub(1),
            Command::Idle(tx) => self.idle.push(tx),
            Command::Settled(tx) => self.settled.push(tx),
            Command::Close(tx) => return Flow::Stop(Some(tx)),
        }
        Flow::Go
    }

    /// A host's job. What is asked meanwhile waits for its end, in order,
    /// but a snapshot is answered at once, as during a turn (a peer's
    /// `hello` never waits on host code), and a close stops the job: its
    /// future is dropped where it waits, and its caller reads Closed. (A job
    /// whose caller gave up stops itself:
    /// [`SessionHandle::with`](crate::SessionHandle::with).)
    async fn job(&mut self, job: Job<D>) {
        self.inside = Inside::of(&self.driven);
        let mut run = job(&mut self.driven);
        loop {
            tokio::select! {
                biased;
                () = &mut run => return,
                cmd = self.rx.recv(), if !self.orphaned => match cmd {
                    Some(Command::Snapshot(tx)) => {
                        let waits = waits(&self.queue, &self.deferred, self.inside.clone());
                        let _ = tx.send(last_said(&self.status, waits, &self.hub));
                    }
                    Some(cmd) => {
                        let close = matches!(cmd, Command::Close(_));
                        self.deferred.push_back(cmd);
                        if close {
                            self.closing = true;
                            return;
                        }
                    }
                    // Every handle is gone, the job's caller with them: it
                    // has stopped itself.
                    None => self.orphaned = true,
                },
            }
        }
    }

    /// The conversation may have changed: say so when it did.
    fn refresh(&mut self) {
        let now = self.driven.status();
        if now != self.status {
            self.status = now;
            self.publish_status(State::Idle);
        }
    }

    /// The conversation now, as a peer reads it, with what waits inside it
    /// asked anew.
    fn snapshot(&mut self, state: State) -> Snapshot {
        self.inside = Inside::of(&self.driven);
        let waits = waits(&self.queue, &self.deferred, self.inside.clone());
        snapshot(&self.status, state, waits, self.hub.last_seq())
    }

    fn publish_status(&mut self, state: State) {
        let status = Outbound::Status(self.snapshot(state));
        self.hub.publish(Path::main(), status);
    }

    /// The end: what waits is refused, the conversation closes what it
    /// started and saves, the stream closes.
    async fn finish(&mut self, reply: Option<oneshot::Sender<()>>) {
        self.ending.cancel();
        for (_, waiters) in self.queue.drain(..) {
            fail(waiters, || SessionError::Closed);
        }
        if let Some(left) = self.leftover.take() {
            let waiters = left.steers.into_iter().flat_map(|s| s.done);
            fail(waiters.collect(), || SessionError::Closed);
        }
        self.driven.close().await;
        self.hub.close();
        wake(&mut self.idle);
        wake(&mut self.settled);
        if let Some(reply) = reply {
            let _ = reply.send(());
        }
        // Anything still asked gets its reply dropped (`let_go`): the
        // handle reads Closed.
    }
}

/// Ends the stream when the driver ends, however it ends: unwinding from a
/// panic, or dropped with its task when the runtime shuts down. Every
/// subscription then ends, so transports and peers see the session go.
struct EndsTheStream(Hub);

impl Drop for EndsTheStream {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// The conversation now, as a peer reads it.
fn snapshot(status: &DrivenStatus, state: State, waits: Waits, last_seq: u64) -> Snapshot {
    // Every field named and no `..` (this crate defines `DrivenStatus`, so
    // `#[non_exhaustive]` allows it): a field `DrivenStatus` gains fails
    // this build until the wire's snapshot carries it.
    let DrivenStatus {
        session,
        model_spec,
        effort,
        usd,
        usd_estimated,
        messages,
        context,
        window,
        compact_at,
        compactions,
        prefix,
        plan_mode,
    } = status;
    let mut now = Snapshot::default();
    now.state = state;
    now.session.clone_from(session);
    now.model_spec.clone_from(model_spec);
    now.effort = effort.map(|e| e.as_str().to_string());
    now.usd = *usd;
    now.usd_estimated = *usd_estimated;
    now.queued = waits.inputs + waits.inside.waiting;
    now.inputs = waits.inputs;
    now.held = waits.inside.held;
    now.waiting = waits.texts;
    now.messages = *messages;
    now.context = *context;
    now.window = *window;
    now.compact_at = *compact_at;
    now.compactions = *compactions;
    now.system_tokens = prefix.map(|p| p.system);
    now.tool_tokens = prefix.map(|p| p.tools);
    now.plan_mode = *plan_mode;
    now.last_seq = last_seq;
    now
}

/// What the stream last said, for a snapshot asked while the conversation is
/// busy between turns (a host's job, an idle tick): what that changes is
/// published once it ends. Its state is the stream's too: `compacting`
/// while a host's /compact runs ([`Hub::set_compacting`]).
fn last_said(status: &DrivenStatus, waits: Waits, hub: &Hub) -> Snapshot {
    snapshot(status, hub.last_state(), waits, hub.last_seq())
}

/// The running turn as a peer reads it, with what waits as `waits` says.
fn running(status: &DrivenStatus, waits: Waits, hub: &Hub) -> Snapshot {
    snapshot(status, State::Running, waits, hub.last_seq())
}

/// How many texts of what waits a snapshot carries.
const SHOWN: usize = 5;

/// How many chars of each a snapshot carries: a host shows one row of it.
const SHOWN_CHARS: usize = 200;

/// What waits for a turn, read at once: together everything a snapshot
/// counts (`Snapshot::queued`), what the conversation would drop if it
/// closed now, and the first of its texts (`Snapshot::waiting`).
#[derive(Debug, Clone)]
struct Waits {
    /// The inputs sent for a turn (`Snapshot::inputs`): those queued, and
    /// those sent while a host's job ran (they wait for its end).
    inputs: usize,
    /// What waits inside the conversation.
    inside: Inside,
    /// The first [`SHOWN`] texts of what waits, oldest first (the queue's,
    /// then the deferred, then the steered), each cut to [`SHOWN_CHARS`].
    texts: Vec<String>,
}

/// What waits inside the conversation, read at once: everything
/// ([`Driven::waiting`]), of it what a gate holds for a person's next turn
/// ([`Driven::held`], `Snapshot::held`), and the steering its control holds
/// ([`AgentControl::queued`], counted in `waiting`, its texts in `texts`).
#[derive(Debug, Clone)]
struct Inside {
    waiting: usize,
    held: usize,
    steered: usize,
    /// The steering its control holds, oldest first.
    texts: Vec<String>,
}

impl Inside {
    fn of(driven: &impl Driven) -> Self {
        let control = driven.control();
        Self {
            waiting: driven.waiting(),
            held: driven.held(),
            steered: control.queued(),
            texts: steered_texts(&control),
        }
    }

    /// While a turn has the conversation (it cannot be asked then): as
    /// read when the turn began, but the control's steering read from
    /// `control` now, and `rewriting` inputs more on their way into the
    /// turn. Steering lands at the turn's next step, so this changes
    /// during it.
    fn steering_now(&self, control: &AgentControl, rewriting: usize) -> Self {
        let steered = control.queued();
        Self {
            waiting: self.waiting.saturating_sub(self.steered) + steered + rewriting,
            held: self.held,
            steered,
            texts: steered_texts(control),
        }
    }
}

/// The control's steered texts, cut to what a snapshot carries: more are
/// counted in `waiting`, never listed past [`SHOWN`].
fn steered_texts(control: &AgentControl) -> Vec<String> {
    let mut texts = control.queued_texts();
    texts.truncate(SHOWN);
    texts
}

/// What waits: the inputs in `queue` and `deferred`, and `inside`.
fn waits<D>(
    queue: &VecDeque<(Input, Vec<Waiter>)>,
    deferred: &VecDeque<Command<D>>,
    inside: Inside,
) -> Waits {
    let sent: Vec<&Input> = deferred
        .iter()
        .filter_map(|cmd| match cmd {
            Command::Submit { input, .. } => Some(input),
            _ => None,
        })
        .collect();
    let inputs = queue.len() + sent.len();
    let mut texts: Vec<String> = Vec::new();
    let mut push = |text: &str| {
        if texts.len() < SHOWN {
            texts.push(text.chars().take(SHOWN_CHARS).collect());
        }
    };
    for (input, _) in queue {
        push(&input.text);
    }
    for input in &sent {
        push(&input.text);
    }
    for text in &inside.texts {
        push(text);
    }
    Waits {
        inputs,
        inside,
        texts,
    }
}

/// Everyone waiting here is told.
fn wake(waiting: &mut Vec<oneshot::Sender<()>>) {
    for w in waiting.drain(..) {
        let _ = w.send(());
    }
}

/// Every waiter gets `why`.
fn fail(waiters: Vec<Waiter>, why: impl Fn() -> SessionError) {
    for w in waiters {
        let _ = w.send(Err(why()));
    }
}

/// Every waiter gets `outcome`.
fn answer(waiters: impl IntoIterator<Item = Waiter>, outcome: &TurnOutcome) {
    for w in waiters {
        let _ = w.send(Ok(outcome.clone()));
    }
}
