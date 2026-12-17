//! [`Backend`]: one handle to a live conversation, whatever runs it; and the
//! values that cross it.

use async_trait::async_trait;
use haest_core::{
    Effort, Message, TurnOutcome,
    session::RewindError,
    side_question::{SideAnswer, SideExchange, SideQuestionError},
};
use haest_wire::{
    Answer, CLOSED, Commands, INVALID_REQUEST, Inventory, MODEL_ERROR, NO_ANSWER, NO_MODEL,
    OTHER_SESSION, OVER_BUDGET, Origin, RETRY_LATER, Snapshot, TURN_OPEN, UNKNOWN_MESSAGE, UNREAD,
};

use crate::Subscription;

/// Input for the conversation, and who it counts as. More may come (an
/// image, a file): a host builds one with [`new`](Self::new),
/// [`human`](Self::human) or [`agent`](Self::agent).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Input {
    /// The text.
    pub text: String,
    /// A person or a program: decides how the turn gate counts it.
    pub origin: Origin,
}

impl Input {
    /// `text` from `origin`.
    #[must_use]
    pub fn new(text: impl Into<String>, origin: Origin) -> Self {
        Self {
            text: text.into(),
            origin,
        }
    }

    /// Input a person wrote.
    #[must_use]
    pub fn human(text: impl Into<String>) -> Self {
        Self::new(text, Origin::Human)
    }

    /// Input from another program or agent.
    #[must_use]
    pub fn agent(text: impl Into<String>) -> Self {
        Self::new(text, Origin::Agent)
    }
}

/// A change to the conversation, or a stop. More may come: a backend's
/// `match` refuses what it does not know with a `_` arm.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Control {
    /// Stop the running turn now, or a person's input the rewriter still
    /// holds (its turn ends aborted); nothing between turns. A person's
    /// interrupt: a durable turn ends there, and a resume does not go on
    /// with it.
    Interrupt,
    /// The model from the next turn on, `provider:model`.
    SetModelSpec(String),
    /// The effort from the next turn on; None = the model's own default.
    SetEffort(Option<Effort>),
    /// A fresh session: new id, empty history.
    Clear,
    /// Cut the conversation back to message `to` of `session` (a frame's
    /// `msg`, under the `session` of the status before it): what came after
    /// it is dropped from what the model reads next
    /// ([`Driven::rewind`](crate::Driven::rewind)), and a `rewound` frame
    /// says so to every peer. Made once the running turn ends; input sent
    /// after it waits for it, so none of it is cut.
    Rewind {
        /// The session the number is of: a /clear numbers a new one from 1
        /// again, so a rewind naming the old one is refused.
        session: String,
        /// The number of the last message to keep.
        to: u64,
    },
    /// EXPERIMENTAL: `event` was sent to the conversation, with `payload`
    /// (JSON; `null` for nothing): the turn that waits for it goes on
    /// ([`Driven::wake`](crate::Driven::wake); haest-runtime's durable
    /// turns). Fails when nothing waits for it, and at once while a turn
    /// runs: nothing waits then, and one kept for later would reach the
    /// turn after its sender heard nothing. Send it again once it waits.
    Wake {
        /// The event's name.
        event: String,
        /// What came with it.
        payload: serde_json::Value,
    },
    /// Compact at this percent of the window from the next check on
    /// (10-99); 0 = the conversation's own settings again.
    SetCompactPercent(u8),
    /// Whether the conversation compacts while idle, before its prompt
    /// cache expires; None: as its own settings say again.
    SetIdleCompact(Option<bool>),
    /// Stop the running subagent with this name, at once, a turn running
    /// or not ([`Aside::stop_agent`](crate::Aside::stop_agent)).
    StopAgent(String),
    /// Hand `text` to the running subagent `name`, at once
    /// ([`Aside::message_agent`](crate::Aside::message_agent)).
    MessageAgent {
        /// The subagent's name.
        name: String,
        /// What is written.
        text: String,
        /// The name the host shows for its writer; None for its default.
        from: Option<String>,
        /// Whose it is: a person's, or another agent's. The subagent reads
        /// an agent's as an agent's, never as the person's.
        origin: Origin,
    },
    /// Stop the background job with this id, at once
    /// ([`Aside::stop_job`](crate::Aside::stop_job)).
    StopJob(String),
}

/// What a backend says about itself once, for a peer's `hello` and a
/// discovery file. More may come: a backend builds one with
/// [`new`](Self::new).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Meta {
    /// The stream's id.
    pub sid: String,
    /// The process the conversation runs in.
    pub pid: u32,
    /// When the session started, ms since the Unix epoch.
    pub started_ms: u64,
}

impl Meta {
    /// The stream `sid`, run by process `pid`, started at `started_ms` (ms
    /// since the Unix epoch). A transport that names files after the id
    /// (haest-transport's Unix socket) refuses one that is not a plain file
    /// name: keep `/` out of it.
    #[must_use]
    pub fn new(sid: impl Into<String>, pid: u32, started_ms: u64) -> Self {
        Self {
            sid: sid.into(),
            pid,
            started_ms,
        }
    }
}

/// The conversation's messages, and the seq of the last frame they include:
/// follow the stream from that seq to stay current. More may come: a
/// backend builds one with [`new`](Self::new).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct History {
    /// The last frame these messages include.
    pub seq: u64,
    /// The messages, oldest first.
    pub messages: Vec<Message>,
    /// Each message's number in the session (what a frame's `msg` and a
    /// `rewind` name), in the same order: None for one the session holds
    /// no number of (a compaction's summary, a result made up for a call a
    /// stop left open).
    pub numbers: Vec<Option<u64>>,
}

impl History {
    /// `messages`, oldest first, current to the frame `seq`; none numbered
    /// ([`with_numbers`](Self::with_numbers)).
    #[must_use]
    pub fn new(seq: u64, messages: Vec<Message>) -> Self {
        let numbers = vec![None; messages.len()];
        Self {
            seq,
            messages,
            numbers,
        }
    }

    /// The same history with each message's number, one per message in
    /// order ([`Driven::numbers_of`](crate::Driven::numbers_of)).
    #[must_use]
    pub fn with_numbers(mut self, numbers: Vec<Option<u64>>) -> Self {
        self.numbers = numbers;
        self
    }
}

/// Why a session refused or could not do what it was asked.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SessionError {
    /// The conversation has ended: nothing more runs.
    #[error("the conversation has ended")]
    Closed,
    /// The turn gate held it: too many turns in a row with no message from a
    /// person. It rides in with the next one.
    #[error("held until a person writes: too many turns in a row started without one")]
    Held,
    /// A person's input no turn read, given back: the person stopped
    /// ([`Control::Interrupt`]) the turn it was for, or the one it was
    /// steered into, first. None of it runs, and the session keeps no copy:
    /// its sender puts it back where it was typed.
    #[error("not run: the turn was stopped before it read this input")]
    Unread,
    /// A person's input no turn could read, given back: a turn left it
    /// unread with no stop, and its second try also ended before reading it
    /// (a wait whose end could not be written). As [`Unread`](Self::Unread),
    /// none of it runs and its sender puts it back; nobody stopped it.
    #[error("not run: a second try also ended before reading this input")]
    Unreadable,
    /// EXPERIMENTAL: an event came while a turn runs
    /// ([`Control::Wake`]): nothing waits for one until
    /// the turn has ended, so it is refused at once, never kept and
    /// delivered after its sender heard nothing. Send it again once the turn
    /// waits ([`retry_later`](Self::retry_later)).
    #[error(
        "a turn runs now, so nothing waits for an event yet: send it again once the turn waits"
    )]
    TurnRuns,
    /// No approval ask with that number waits (answered, withdrawn, or never asked).
    #[error("no approval ask {ask} is waiting")]
    NoSuchAsk {
        /// The ask's number.
        ask: u64,
    },
    /// The conversation could not make the change (a model it cannot use, a
    /// session file it cannot create).
    #[error("{what} failed")]
    Control {
        /// What was asked, in a word or two ("set the model").
        what: &'static str,
        /// Why it failed.
        #[source]
        source: haest_core::error::BoxError,
    },
    /// A side question has no answer ([`Backend::side_question`]): why is
    /// its source.
    #[error("the side question has no answer")]
    SideQuestion(#[source] SideQuestionError),
    /// The conversation was not cut back ([`Control::Rewind`]):
    /// why is its source. Nothing changed.
    #[error("the rewind was refused")]
    Rewind(#[source] RewindError),
    /// This conversation does not do what was asked (a backend that answers
    /// no side question).
    #[error("this conversation does not {what}")]
    Unsupported {
        /// What it does not do, as a verb phrase ("answer side questions").
        what: &'static str,
    },
}

impl SessionError {
    /// Whether the same request may be taken later, sent again as it is
    /// ([`TurnRuns`](Self::TurnRuns)): a transport says so on the wire
    /// (`haest_wire::RETRY_LATER`).
    #[must_use]
    pub fn retry_later(&self) -> bool {
        matches!(self, Self::TurnRuns)
    }

    /// The refusal's code on the wire, for a program: [`RETRY_LATER`] for
    /// [`TurnRuns`](Self::TurnRuns), [`CLOSED`] for [`Closed`](Self::Closed),
    /// [`UNREAD`] for [`Unread`](Self::Unread) and
    /// [`Unreadable`](Self::Unreadable),
    /// and a side question's by why it has no answer ([`INVALID_REQUEST`]
    /// for an empty one, [`OVER_BUDGET`], [`NO_MODEL`], [`MODEL_ERROR`],
    /// [`NO_ANSWER`], and [`CLOSED`] when it was cancelled, which a session
    /// does only as it closes), and a rewind's by why it was refused
    /// ([`UNKNOWN_MESSAGE`], [`OTHER_SESSION`], [`TURN_OPEN`]). None for the
    /// rest.
    #[must_use]
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::TurnRuns => Some(RETRY_LATER),
            Self::Closed => Some(CLOSED),
            Self::Unread | Self::Unreadable => Some(UNREAD),
            Self::Rewind(why) => match why {
                RewindError::UnknownMessage { .. } => Some(UNKNOWN_MESSAGE),
                RewindError::OtherSession { .. } => Some(OTHER_SESSION),
                RewindError::TurnOpen => Some(TURN_OPEN),
                // The file could not be read or written, or there is none:
                // nothing a program does differently. A reason newer than
                // this crate too.
                _ => None,
            },
            Self::SideQuestion(why) => match why {
                SideQuestionError::NoQuestion => Some(INVALID_REQUEST),
                SideQuestionError::OverBudget { .. } => Some(OVER_BUDGET),
                SideQuestionError::Model(_) => Some(NO_MODEL),
                SideQuestionError::Failed { .. } => Some(MODEL_ERROR),
                SideQuestionError::NoAnswer { .. } => Some(NO_ANSWER),
                SideQuestionError::Cancelled { .. } => Some(CLOSED),
                // A reason newer than this crate.
                _ => None,
            },
            _ => None,
        }
    }
}

/// One handle to a live conversation: watch it, send it turns, change it,
/// stop it. Transports take any `impl Into<`[`BackendRef`]`>`, so they serve
/// a local session ([`SessionHandle`](crate::SessionHandle), handed over as
/// `session.clone()`) and any other backend alike.
///
/// A call takes its place in the conversation when it is first polled, as
/// [`SessionHandle`](crate::SessionHandle)'s do: a transport starts a peer's
/// requests in the order the peer sent them, each once the one before it
/// was first polled, so a backend that queues a call only later may see them
/// out of order.
///
/// [`SessionHandle`](crate::SessionHandle)'s docs drive one.
#[async_trait]
pub trait Backend: Send + Sync {
    /// Who this is, for a peer's `hello`.
    fn meta(&self) -> Meta;

    /// Queue `input`: it joins a running turn at its next step, or runs as a
    /// turn of its own. Returns once it is queued.
    ///
    /// # Errors
    ///
    /// [`SessionError::Closed`] once the conversation ended.
    async fn submit(&self, input: Input) -> Result<(), SessionError>;

    /// [`submit`](Self::submit), then wait for the end of the turn it
    /// entered history in.
    ///
    /// # Errors
    ///
    /// [`SessionError::Closed`]; [`SessionError::Held`] when the turn gate
    /// held it; [`SessionError::Unread`] when a person's input is given back,
    /// the person having stopped the turn before it read it.
    async fn turn(&self, input: Input) -> Result<TurnOutcome, SessionError>;

    /// Change the conversation. [`Control::Interrupt`] acts at once, as do
    /// the controls of its background work ([`Control::StopAgent`],
    /// [`Control::MessageAgent`], [`Control::StopJob`]), and [`Control::Wake`]
    /// is refused at once while a turn runs; the rest wait for the running
    /// turn to end.
    ///
    /// # Errors
    ///
    /// [`SessionError::Closed`]; [`SessionError::Control`] when the change
    /// failed (nothing changed then).
    async fn control(&self, control: Control) -> Result<(), SessionError>;

    /// A peer's answer to an approval ask.
    ///
    /// # Errors
    ///
    /// [`SessionError::NoSuchAsk`].
    async fn answer(&self, ask: u64, answer: Answer) -> Result<(), SessionError>;

    /// The stream's frames after `after`, then every new one (see [`Subscription`]).
    fn subscribe(&self, after: u64) -> Subscription;

    /// The conversation now. A transport asks it first for every peer's
    /// `hello`, and a peer may give up on one that is slow: answer at once,
    /// while a turn or other work runs too.
    ///
    /// # Errors
    ///
    /// [`SessionError::Closed`].
    async fn snapshot(&self) -> Result<Snapshot, SessionError>;

    /// The messages and the seq they are current to. Asked during a turn, a
    /// host's job ([`SessionHandle::with`](crate::SessionHandle::with)) or an
    /// idle tick, it answers when that ends (the running turn's frames are
    /// in the ring); a job may run for minutes, or wait on its host.
    ///
    /// # Errors
    ///
    /// [`SessionError::Closed`].
    async fn history(&self) -> Result<History, SessionError>;

    /// What the conversation has to offer ([`Inventory`] lists the parts).
    /// Asked during a turn, a host's
    /// job ([`SessionHandle::with`](crate::SessionHandle::with)) or an idle
    /// tick, it answers when that ends; a job may run for minutes, or wait
    /// on its host. Default: an empty one, for a backend that keeps no
    /// inventory; a backend that wraps another forwards it.
    ///
    /// # Errors
    ///
    /// [`SessionError::Closed`].
    async fn inventory(&self) -> Result<Inventory, SessionError> {
        Ok(Inventory::default())
    }

    /// The slash commands and skills the conversation answers, with what
    /// each says of itself ([`Commands`] lists the parts). Asked during a
    /// turn, a host's job ([`SessionHandle::with`](crate::SessionHandle::with))
    /// or an idle tick, it answers when that ends, as
    /// [`inventory`](Self::inventory) does. Default: an empty one, for a
    /// backend that answers no commands; a backend that wraps another
    /// forwards it.
    ///
    /// # Errors
    ///
    /// [`SessionError::Closed`].
    async fn commands(&self) -> Result<Commands, SessionError> {
        Ok(Commands::default())
    }

    /// Ask the conversation's model `question` beside the conversation,
    /// with the conversation as it stands now as its context, then
    /// `earlier`'s exchanges, oldest first (haest-core's
    /// [`AgentView::side_question`](haest_core::AgentView::side_question)).
    /// Answer while a turn runs too: never wait for it, never stop it, and
    /// add nothing to the conversation's history. What it cost is the
    /// conversation's spend: on its ledger, and in the `usd` of the next
    /// status frame (published before the answer between turns, with the
    /// running turn's end otherwise). Default: refused, for a backend that
    /// answers none; a backend that wraps another forwards it.
    ///
    /// # Errors
    ///
    /// [`SessionError::SideQuestion`] when it has no answer;
    /// [`SessionError::Closed`]; [`SessionError::Unsupported`] by default.
    async fn side_question(
        &self,
        question: &str,
        earlier: &[SideExchange],
    ) -> Result<SideAnswer, SessionError> {
        let _ = (question, earlier);
        Err(SessionError::Unsupported {
            what: "answer side questions",
        })
    }

    /// End the conversation: the running turn is stopped, then everything it
    /// started is stopped and its session saved. Returns once that is done.
    async fn close(&self);
}

haest_core::plug_ref! {
    /// A [`Backend`], shared: what a transport holds while it serves one,
    /// a clone per connection. Built from the backend itself (a
    /// [`SessionHandle`](crate::SessionHandle) clone), or from an `Arc` of
    /// one the host keeps too. Its `Debug` shows the stream's id.
    pub struct BackendRef(dyn Backend);
    debug(backend, f) { f.debug_tuple("BackendRef").field(&backend.meta().sid).finish() }
}
