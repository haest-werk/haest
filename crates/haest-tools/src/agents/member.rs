//! A member's life as its parent sees it: the start that may refuse or run it
//! elsewhere ([`SubagentParent::start_member`](super::SubagentParent::start_member)),
//! the run it hands back ([`Member`], over a [`MemberRun`]), and how it ended
//! ([`MemberEnd`]).

use std::{fmt, path::PathBuf, time::Duration};

use async_trait::async_trait;
use haest_core::{
    SharedDeps,
    caps::SubagentCaps,
    messages::{ErrorKind, Usage},
    remedy::Limit,
};

use super::SpawnInput;

/// One member's own caps: its turn's spend, model calls and wall clock. 0 (or
/// a zero duration) is no cap, as in [`TurnCaps`](haest_core::caps::TurnCaps).
///
/// Built with [`new`](Self::new), or from the tree's caps, so a cap it gains
/// later breaks no host; its fields read as they are.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MemberCaps {
    /// Its turn's spend in USD.
    pub usd: f64,
    /// Its turn's model calls.
    pub steps: u32,
    /// Its turn's wall clock.
    pub time: Duration,
}

impl MemberCaps {
    /// A turn of at most `usd`, `steps` model calls and `time`; 0 is no cap.
    pub const fn new(usd: f64, steps: u32, time: Duration) -> Self {
        Self { usd, steps, time }
    }
}

impl From<SubagentCaps> for MemberCaps {
    /// The per-agent caps of the tree's caps.
    fn from(c: SubagentCaps) -> Self {
        Self {
            usd: c.usd,
            steps: c.steps,
            time: c.time,
        }
    }
}

/// What the hub knows of a member about to start: who it is, what it was
/// asked, and how it would run if the parent changes nothing.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MemberStart {
    /// Its address, unique in the hub.
    pub name: String,
    /// Its id, unique across hubs: the key of every [`SubagentEvent`](super::SubagentEvent).
    pub id: String,
    /// The agent that started it.
    pub parent: String,
    /// How deep it runs (a subagent of main is 1).
    pub depth: u32,
    /// The Agent call: description, prompt, model spec, kind, background, budget.
    pub input: SpawnInput,
    /// The model spec it runs on unless its run names another: the call's,
    /// else the parent's default. A name the call gives (`haiku`) is the
    /// spec the parent's resolver turned it into
    /// ([`model_spec_for`](haest_core::ModelResolver::model_spec_for)); one
    /// it could not use is here as given, and the call is refused once the
    /// member is built unless its run names a spec of its own
    /// ([`MemberRun::model_spec`]).
    pub model_spec: String,
    /// The caps it runs under unless its run names others: the hub's, or the
    /// call's budget within them.
    pub caps: MemberCaps,
    /// Where it works unless its run names another place: where it worked
    /// before, for one that is resumed or restored, else its starter's own
    /// [`MemberRun::cwd`]. None is the conversation's directory.
    pub cwd: Option<PathBuf>,
}

/// What a member left in the place it worked in ([`MemberRun::closing`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Left {
    /// Where.
    pub cwd: PathBuf,
    /// What whoever reads the member's answer is told below it.
    pub note: String,
}

impl Left {
    /// Work left in `cwd`, `note` saying so.
    pub fn new(cwd: impl Into<PathBuf>, note: impl Into<String>) -> Self {
        Self {
            cwd: cwd.into(),
            note: note.into(),
        }
    }
}

/// How a member's turn ended.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Ending {
    /// It ended its turn with an answer.
    Answered,
    /// StopAgent (or the hub's `stop_all`) stopped it.
    Stopped,
    /// The turn that started it, a foreground member's caller, was cancelled.
    CallerCancelled,
    /// A cap stopped its turn, or it was told to wind down
    /// ([`wind_down`](haest_core::wind_down)) and concluded with what it had.
    /// Made with [`Ending::capped`].
    #[non_exhaustive]
    Capped {
        /// Which cap, as the loop said it, or the meter it wound down on.
        why: String,
        /// The cap that stopped it, when the loop named one; None for a
        /// wind-down, which no cap stopped.
        limit: Option<Limit>,
    },
    /// Its turn failed (a model error, a refusal) or ended with no answer.
    /// Made with [`Ending::failed`].
    #[non_exhaustive]
    Failed {
        /// Why, as the loop said it.
        why: String,
        /// What sort of failure, when a failed model call named it.
        kind: Option<ErrorKind>,
    },
    /// Its loop panicked.
    Crashed(
        /// The panic's message.
        String,
    ),
    /// EXPERIMENTAL: the hub suspended it to go on later
    /// ([`SubagentHub::suspend_all`](super::SubagentHub::suspend_all): a host
    /// that closes while its durable turn is not over). Its run is kept
    /// unfinished, and a background one's answer is not handed back: the
    /// member goes on when the conversation is resumed.
    Suspended,
}

impl Ending {
    /// [`Ending::Capped`]: `why`, the cap `limit` when one is named.
    ///
    /// ```
    /// use haest_core::remedy::Limit;
    /// use haest_tools::Ending;
    ///
    /// let capped = Ending::capped("40 model calls", Some(Limit::SubagentSteps(40)));
    /// assert!(matches!(capped, Ending::Capped { limit: Some(_), .. }));
    /// ```
    pub fn capped(why: impl Into<String>, limit: Option<Limit>) -> Self {
        Self::Capped {
            why: why.into(),
            limit,
        }
    }

    /// [`Ending::Failed`]: `why`, of sort `kind` when one is named.
    pub fn failed(why: impl Into<String>, kind: Option<ErrorKind>) -> Self {
        Self::Failed {
            why: why.into(),
            kind,
        }
    }

    /// Whether the agent stopped before it finished its work: a cap, a
    /// wind-down, a failure, a crash. A stop its parent asked for, a
    /// cancelled caller and a suspend are not: the parent knows why.
    pub fn stopped_early(&self) -> bool {
        matches!(
            self,
            Self::Capped { .. } | Self::Failed { .. } | Self::Crashed(_)
        )
    }
}

/// What a member's turn spent, already charged to the ledger by its own loop.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spend {
    /// Its turn's tokens and cost, every model call and tool spend included.
    pub usage: Usage,
    /// The model calls it made.
    pub model_calls: u32,
}

impl Spend {
    /// The USD it spent; 0 when no call reported a price.
    pub fn usd(&self) -> f64 {
        self.usage.cost_usd.unwrap_or(0.0)
    }
}

/// A member's end, handed to its run ([`MemberRun::end`]).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MemberEnd {
    /// How its turn ended.
    pub ending: Ending,
    /// Its answer as its caller gets it: the final text, any "stopped early"
    /// note, and messages that reached it too late.
    pub answer: String,
    /// What it spent.
    pub spend: Spend,
}

/// A started member's run: what its parent decided about it, and where its
/// end goes. Wrapped in a [`Member`] and returned by
/// [`SubagentParent::start_member`](super::SubagentParent::start_member);
/// every method has a default, so [`Member::in_process`] (all defaults) is
/// the member haest has always run.
///
/// # Examples
///
/// A run kept by the host: it names the model spec its start resolved, tighter
/// caps, and hears the end.
///
/// ```
/// use std::{sync::mpsc, time::Duration};
///
/// use async_trait::async_trait;
/// use haest_tools::{Ending, Member, MemberCaps, MemberEnd, MemberRun};
///
/// struct NodeRun {
///     model_spec: String,
///     closed: mpsc::Sender<(Ending, f64)>,
/// }
///
/// #[async_trait]
/// impl MemberRun for NodeRun {
///     fn model_spec(&self) -> Option<String> {
///         Some(self.model_spec.clone())
///     }
///     fn caps(&self) -> Option<MemberCaps> {
///         Some(MemberCaps::new(0.2, 10, Duration::from_secs(120)))
///     }
///     async fn end(self: Box<Self>, end: MemberEnd) {
///         // Here the host would close its run: flush its records, then stop it.
///         let _ = self.closed.send((end.ending, end.spend.usd()));
///     }
/// }
///
/// let (closed, _ends) = mpsc::channel();
/// // What start_member hands back.
/// let member = Member::new(NodeRun { model_spec: "openrouter:a/b".into(), closed });
/// # let _ = member;
/// ```
///
/// [`SubagentParent::start_member`](super::SubagentParent::start_member)
/// has a parent that returns one.
#[async_trait]
pub trait MemberRun: Send + Sync {
    /// The model spec it runs on (a host may resolve a short name); None =
    /// the call's, else the parent's default ([`MemberStart::model_spec`]).
    fn model_spec(&self) -> Option<String> {
        None
    }
    /// Its turn's caps; None = [`MemberStart::caps`]. The subagent note
    /// tells the member these.
    fn caps(&self) -> Option<MemberCaps> {
        None
    }
    /// Its own shared deps (models over its own credentials, hooks that keep
    /// its own records); None = the parent's
    /// [`deps`](super::SubagentParent::deps).
    ///
    /// Its own deps are used as they are, hooks included; with the parent's,
    /// the member persists nothing and its tools' inner calls go to
    /// [`on_subagent`](super::SubagentParent::on_subagent). Either way the
    /// hub sets its tools, its system prompt and its turn caps.
    fn deps(&self) -> Option<SharedDeps> {
        None
    }
    /// The directory it works in; None = [`MemberStart::cwd`], else its
    /// deps'. The agents it starts work there too, and a resume of it comes
    /// back with it as [`MemberStart::cwd`]. A start that asks for an
    /// [`isolation`](SpawnInput::isolation) names one here, or is refused.
    fn cwd(&self) -> Option<PathBuf> {
        None
    }
    /// Its turn is over as `ending`: what it left in a place of its own, for
    /// whoever reads its answer. Awaited before [`end`](Self::end), whenever
    /// that is called.
    async fn closing(&self, ending: &Ending) -> Option<Left> {
        let _ = ending;
        None
    }
    /// Its turn is over and it has left the hub: how it ended, its answer and
    /// its spend. Awaited before the answer goes back to its caller (or to
    /// whoever reads a background answer).
    ///
    /// Called at most once: once for every run that ends, a run whose
    /// caller gave up included ([`Ending::CallerCancelled`]), and one whose
    /// [`on_subagent`](super::SubagentParent::on_subagent) panicked on a
    /// loop event ([`Ending::Crashed`]). Not called when the run never ends:
    /// `on_subagent` panicked on its `Started` or `Stopped` event,
    /// [`on_activity`](super::SubagentParent::on_activity) panicked, or the
    /// runtime shut down. Its seat is given back either way.
    ///
    /// A member resumed after a cap
    /// ([`SubagentCaps::resumes`](haest_core::caps::SubagentCaps::resumes))
    /// is a new run, from a new
    /// [`start_member`](super::SubagentParent::start_member) that comes only
    /// after this returns. A run (a spawn's or a resume's) that panics while
    /// its agent is built (in [`model_spec`](Self::model_spec),
    /// [`caps`](Self::caps) or [`deps`](Self::deps)) hears its end too, as
    /// [`Ending::Crashed`].
    async fn end(self: Box<Self>, end: MemberEnd) {
        let _ = end;
    }
}

/// The default member: every [`MemberRun`] default.
struct InProcessRun;

impl MemberRun for InProcessRun {}

/// A started member, as
/// [`SubagentParent::start_member`](super::SubagentParent::start_member)
/// hands it back: [`Member::in_process`] (the default), or a host's own
/// [`MemberRun`] ([`Member::new`], or `.into()` from one).
pub struct Member(Box<dyn MemberRun>);

impl Member {
    /// A member run by `run`: its model spec, caps and deps where it names
    /// them, and its end.
    pub fn new(run: impl MemberRun + 'static) -> Self {
        Self(Box::new(run))
    }

    /// The default member: a loop in this process on the parent's deps, the
    /// call's model spec and the hub's caps. What
    /// [`SubagentParent::start_member`](super::SubagentParent::start_member)
    /// returns unless a parent says otherwise.
    pub fn in_process() -> Self {
        Self::new(InProcessRun)
    }

    pub(super) fn run(&self) -> &dyn MemberRun {
        &*self.0
    }

    pub(super) fn into_run(self) -> Box<dyn MemberRun> {
        self.0
    }
}

impl Default for Member {
    fn default() -> Self {
        Self::in_process()
    }
}

impl<T: MemberRun + 'static> From<T> for Member {
    fn from(run: T) -> Self {
        Self::new(run)
    }
}

impl fmt::Debug for Member {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Member")
            .field("model_spec", &self.0.model_spec())
            .field("caps", &self.0.caps())
            .finish_non_exhaustive()
    }
}
