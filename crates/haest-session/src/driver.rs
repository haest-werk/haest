//! The session driver: owns the [`Driven`] on its own task, runs one turn at
//! a time, makes changes between turns, and decides what runs next.

mod change;
mod give_back;
mod idle;
mod settle;
mod sink;
mod steering;
mod turn;

use std::{collections::VecDeque, panic::AssertUnwindSafe, time::Duration};

use futures::FutureExt as _;
use haest_core::TurnOutcome;
use haest_wire::{Origin, Outbound, Path, Snapshot, State};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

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

/// Input steered into the last turn and not read by its end, each under
/// its receipt, in the order it went in: it runs next. The person's is
/// given back if the person stops before it runs.
struct Leftover {
    steers: Vec<steering::Steer>,
    /// How the turn it was steered into ended: theirs, if its text is gone.
    outcome: TurnOutcome,
}

/// The next turn: its input, who waits for it, and what the last turn
/// left that rides along unread on the control (see [`Driver::next_turn`]).
struct Next {
    input: TurnInput,
    waiters: Vec<Waiter>,
    carried: Vec<steering::Steer>,
}

impl Next {
    fn new(input: TurnInput, waiters: Vec<Waiter>) -> Self {
        Self {
            input,
            waiters,
            carried: Vec::new(),
        }
    }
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

    /// The next turn to run, and who waits for it: what the last turn left
    /// unread, then the next turn nobody asked for
    /// ([`Driven::next_agent_turn`]), then the queued inputs in order (a
    /// person's through `human_turn`, another program's through the gate).
    ///
    /// What the last turn left with a person's in it runs as the person's
    /// turn, on their texts alone, taken off the control by receipt; the
    /// rest stays queued there, carried into that turn as steered into it,
    /// so a stop in it gives back only the person's. With none of theirs,
    /// what was left runs with what arrived since
    /// ([`Driven::take_unread`]), through the gate.
    fn next_turn(&mut self) -> Option<Next> {
        if let Some(left) = self.leftover.take() {
            let control = self.driven.control();
            let (humans, carried): (Vec<_>, Vec<_>) =
                left.steers.into_iter().partition(|s| s.human);
            let (mut texts, mut waiters) = (Vec::new(), Vec::new());
            for steer in humans {
                match control.withdraw(steer.id) {
                    Some(text) => {
                        texts.push(text);
                        waiters.extend(steer.done);
                    }
                    // A request between turns took it: it went with that turn.
                    None => answer(steer.done, &left.outcome),
                }
            }
            if !texts.is_empty() {
                let input = TurnInput::HumanRewritten(texts.join("\n\n"));
                return Some(Next {
                    input,
                    waiters,
                    carried,
                });
            }
            let waiters: Vec<Waiter> = carried.into_iter().flat_map(|s| s.done).collect();
            match self.driven.take_unread() {
                Some(text) => match self.driven.gate_agent(text) {
                    Some(text) => return Some(Next::new(TurnInput::Ready(text), waiters)),
                    None => fail(waiters, || SessionError::Held),
                },
                None => answer(waiters, &left.outcome),
            }
        }
        if let Some(text) = self.driven.next_agent_turn() {
            return Some(Next::new(TurnInput::Ready(text), Vec::new()));
        }
        while let Some((input, waiters)) = self.queue.pop_front() {
            match input.origin {
                Origin::Human => return Some(Next::new(TurnInput::Human(input.text), waiters)),
                Origin::Agent => match self.driven.gate_agent(input.text) {
                    Some(text) => return Some(Next::new(TurnInput::Ready(text), waiters)),
                    None => fail(waiters, || SessionError::Held),
                },
            }
        }
        None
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
                        let waits = waits(&self.queue, &self.deferred, self.inside);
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
        let waits = waits(&self.queue, &self.deferred, self.inside);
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

/// What waits for a turn, read at once: together everything a snapshot
/// counts (`Snapshot::queued`), what the conversation would drop if it
/// closed now.
#[derive(Debug, Clone, Copy)]
struct Waits {
    /// The inputs sent for a turn (`Snapshot::inputs`): those queued, and
    /// those sent while a host's job ran (they wait for its end).
    inputs: usize,
    /// What waits inside the conversation.
    inside: Inside,
}

/// What waits inside the conversation, read at once: everything
/// ([`Driven::waiting`]), and of it what a gate holds for a person's next
/// turn ([`Driven::held`], `Snapshot::held`).
#[derive(Debug, Clone, Copy)]
struct Inside {
    waiting: usize,
    held: usize,
}

impl Inside {
    fn of(driven: &impl Driven) -> Self {
        Self {
            waiting: driven.waiting(),
            held: driven.held(),
        }
    }
}

/// What waits: the inputs in `queue` and `deferred`, and `inside`.
fn waits<D>(
    queue: &VecDeque<(Input, Vec<Waiter>)>,
    deferred: &VecDeque<Command<D>>,
    inside: Inside,
) -> Waits {
    let sent = (deferred.iter()).filter(|cmd| matches!(cmd, Command::Submit { .. }));
    let inputs = queue.len() + sent.count();
    Waits { inputs, inside }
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
