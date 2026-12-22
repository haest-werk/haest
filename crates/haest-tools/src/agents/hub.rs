//! THE AGENT HUB: every subagent of one conversation, and the post office
//! between them (the default [`AgentDirectory`]).

use std::{
    fmt,
    sync::{Arc, Mutex, MutexGuard},
};

use async_trait::async_trait;
use haest_core::{Tools, caps::SubagentBudgets, newest::Newest, tool::ToolContext};
use tokio_util::sync::CancellationToken;

use super::{
    AgentDirectory, AgentDirectoryRef, AgentError, AgentMessage, AgentRef, AgentToolOptions,
    SpawnInput, SpawnOutcome, SubagentCaps, SubagentParentRef,
    members::{Members, run_id},
    tools::agent_tools,
};

mod close;
mod durable;
mod member_run;
mod post;
mod reopen;
mod seat;
mod settle;
mod sidechain;
mod start;
mod warm;
mod weak;

pub use durable::Halted;
use durable::Journal;
pub(crate) use durable::on_resume;
use seat::Seat;
use settle::{Open, Work};
use warm::Warmer;
pub(crate) use weak::WeakHub;

/// Every subagent of one conversation, run in this process: the default
/// [`AgentDirectory`].
///
/// A spawn checks the caps (depth, and how many run at once across the tree),
/// takes a unique name, and builds an [`Agent`] from the parent's
/// [`deps`](super::SubagentParent::deps) with its own tools (the parent's
/// [`subagent_tools`](super::SubagentParent::subagent_tools) for its kind minus the
/// task tools, plus its own agent tools), its own system prompt (the parent's, then
/// [`subagent_note`](super::subagent_note)) and its own turn caps. It runs one
/// turn; its final answer is the result.
///
/// - Before its loop exists, the parent's
///   [`start_member`](super::SubagentParent::start_member) runs it here (the
///   default) or on a run of the host's own, or refuses the spawn. That run
///   ([`MemberRun`](super::MemberRun)) may name the member's model spec, caps and
///   deps, and its [`end`](super::MemberRun::end) hears how the member ended,
///   its answer and its spend before the answer goes back.
/// - A foreground agent stops with the caller's turn; a background one runs
///   on, and its answer is steered into the subagent that started it, or
///   handed to the parent's [`submit_answer`](crate::Inbox::submit_answer)
///   when main started it or its starter has finished.
///   [`idle`](Self::idle) says when nothing is in flight, every answer
///   handed back (an agent leaves [`running`](Self::running) before that);
///   [`settled`](Self::settled) waits for it.
/// - A message ([`deliver`](AgentDirectory::deliver), an agent's or the person's, as
///   its [`Sender`](super::Sender) says) lands at the receiver's next step; one
///   for "main" goes to the parent's inbox. Messages that reach an agent after
///   it finished are appended to its answer, unread.
/// - A finished agent's name stays taken, so a message for it is refused, never
///   delivered to a newcomer. With [`SubagentCaps::resumes`] above 0, one
///   that ended, however it ended, keeps its history (in this process
///   only), and a message from main to it resumes it as a new turn.
/// - A crash inside a subagent comes back as its answer, never as a panic.
///
/// A hub is a cheap handle: clones share the subagents. The agent tools it
/// hands out ([`tools_for`](Self::tools_for)) hold a clone; its subagents'
/// own hold none, since the hub keeps them.
///
/// A subagent kept with its history in memory gets main's idle treatment
/// as the conversation's cache policy says
/// ([`SharedDeps::cache_policy`](haest_core::SharedDeps::cache_policy)): pings
/// that keep its prompt cache warm, or a compaction before it expires, on a
/// task of its own, whatever main is doing, each on the conversation's
/// spend. They end when it is let go or resumed, and all of them with the
/// hub.
///
/// # Panics
///
/// A spawn or a resume outside a tokio runtime: every subagent runs on a
/// task of its own.
///
/// # Examples
///
/// ```
/// use async_trait::async_trait;
/// use haest_core::{
///     SharedDeps, ToolRef, Tools,
///     caps::SubagentCaps,
///     provider::Effort,
///     // haest-core's `testing` feature: a provider that answers from a script.
///     testing::{ScriptedProvider, text_answer},
///     workspace::ShutWorkspace,
/// };
/// use haest_tools::{
///     AgentDirectory, AgentRef, Inbox, InstructionFiles, SpawnInput, SubagentHub, SubagentParent,
/// };
/// use tokio_util::sync::CancellationToken;
///
/// struct Parent(ScriptedProvider);
///
/// impl Inbox for Parent {
///     fn submit(&self, text: String) {
///         println!("for main: {text}");
///     }
/// }
///
/// #[async_trait]
/// impl SubagentParent for Parent {
///     fn deps(&self) -> SharedDeps {
///         SharedDeps::new(self.0.resolver(), "/", ShutWorkspace)
///     }
///     fn base_tools(&self) -> Tools {
///         Tools::new()
///     }
///     async fn system_prompt(&self, _model: &str, _tools: &[ToolRef], _files: InstructionFiles) -> String {
///         "You are a helper.".into()
///     }
///     fn default_model(&self) -> (String, Option<Effort>) {
///         ("scripted:m".into(), None)
///     }
/// }
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), haest_core::error::BoxError> {
/// let provider = ScriptedProvider::new([text_answer("42 files")]);
/// let hub = SubagentHub::new(Parent(provider), SubagentCaps::default());
///
/// // Main's agent tools; a host adds them to main's tool list.
/// let tools = hub.tools_for(&AgentRef::main());
/// let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
/// assert_eq!(names, ["Agent", "SendMessage", "TaskStop"]);
/// assert_eq!(names, haest_tools::AGENT_TOOLS);
///
/// // What the Agent tool does: one subagent turn, its final answer back.
/// let input = SpawnInput::new("How many files are there?").with_description("count files");
/// let out = hub.spawn(&AgentRef::main(), input, &CancellationToken::new()).await?;
/// assert_eq!(out.text, "42 files");
/// assert!(hub.running().is_empty());
/// # Ok(())
/// # }
/// ```
///
/// [`Agent`]: haest_core::Agent
#[derive(Clone)]
pub struct SubagentHub(Arc<Inner>);

/// What a hub's clones share.
struct Inner {
    parent: SubagentParentRef,
    caps: SubagentCaps,
    run_id: String,
    members: Mutex<Members>,
    /// The running set after the latest start or end, for the parent's
    /// `on_activity`.
    activity: Newest<Vec<String>>,
    /// Spawns in flight, for [`SubagentHub::idle`] and [`SubagentHub::settled`].
    work: Arc<Work>,
    /// The kept members' idle ticks (T154).
    warmer: Warmer,
}

impl SubagentHub {
    /// A hub with no subagents yet, over `parent` (the parent itself, or an
    /// `Arc` of one the host keeps too), under `caps`.
    pub fn new(parent: impl Into<SubagentParentRef>, caps: SubagentCaps) -> Self {
        Self(Arc::new(Inner {
            parent: parent.into(),
            caps,
            run_id: run_id(),
            members: Mutex::default(),
            activity: Newest::new(),
            work: Arc::default(),
            warmer: Warmer::default(),
        }))
    }

    /// The caps as they are now: the parent may change a subagent's spend.
    fn caps(&self) -> SubagentCaps {
        let caps = self.0.caps;
        let usd = (self.0.parent.subagent_usd()).map_or(caps.usd, |human| human.usd);
        SubagentCaps { usd, ..caps }
    }

    /// The members' table, held until the guard drops. Never held while the
    /// parent's code or a member runs, so a poisoned one is a bug here.
    fn lock_members(&self) -> MutexGuard<'_, Members> {
        self.0
            .members
            .lock()
            .expect("the subagent hub's members lock poisoned")
    }

    /// Names of the subagents running now.
    pub fn running(&self) -> Vec<String> {
        let members = self.lock_members();
        members.running().map(|m| m.me.name.clone()).collect()
    }

    /// The agent tools `me` gets: Agent only while it may still nest (and
    /// `max_concurrent` is not 0), SendMessage and StopAgent always. The Agent
    /// tool offers the parent's kinds of subagent
    /// ([`SubagentParent::agent_tool_options`](super::SubagentParent::agent_tool_options)),
    /// and a `budget` when [`SubagentCaps::budgets`] is on (above the caps
    /// for main under `main`); main's SendMessage resumes a subagent that
    /// ended when [`SubagentCaps::resumes`] is above 0; and the Agent tool
    /// takes `omit_context` when [`SubagentCaps::omit_context`] is on, and
    /// `isolation` when [`SubagentCaps::isolation`] is. A
    /// program's Agent line says `max_concurrent`.
    pub fn tools_for(&self, me: &AgentRef) -> Tools {
        self.tools_over(self.clone(), me)
    }

    /// The agent tools of a subagent of this hub: as [`tools_for`](Self::tools_for)'s,
    /// over a handle that does not keep the hub alive. The hub owns its
    /// subagents (each run, each one kept with its agent, T154), never the
    /// other way round, so a kept agent's tools make no cycle.
    pub(super) fn member_tools(&self, me: &AgentRef) -> Tools {
        self.tools_over(self.downgrade(), me)
    }

    /// `me`'s agent tools over `directory`.
    fn tools_over(&self, directory: impl Into<AgentDirectoryRef>, me: &AgentRef) -> Tools {
        let directory = directory.into();
        let mut tools = agent_tools(directory.clone(), me.clone(), self.tool_options(me));
        // TaskStop over this hub and the parent's jobs: always there for
        // a hub's agents, so stopping never depends on the agent tools'
        // options carrying a service handle.
        if let Some(stop) = super::task_stop_tool(Some(directory), self.0.parent.jobs()) {
            tools.push(stop);
        }
        tools
    }

    /// What [`tools_for`](Self::tools_for) changes about `me`'s agent tools.
    pub(super) fn tool_options(&self, me: &AgentRef) -> AgentToolOptions {
        let (caps, main) = (self.caps(), me.depth == 0);
        AgentToolOptions {
            can_spawn: me.depth < caps.max_depth && caps.max_concurrent > 0,
            budget_caps: (caps.budgets != SubagentBudgets::Off).then(|| self.budget_caps()),
            budget_reach: self.reach(main),
            reopen: caps.resumes > 0 && main,
            max_concurrent: Some(caps.max_concurrent),
            caps: Some(caps),
            omit_context: caps.omit_context,
            isolation: caps.isolation,
            ..self.0.parent.agent_tool_options()
        }
    }

    /// A fresh conversation (the human's /clear): the subagents kept after
    /// their end to be resumed ([`SubagentCaps::resumes`]) are let go with
    /// the history that started them, and one running now (resumed or not)
    /// is not kept when it ends later; a message to any of them is refused
    /// as finished.
    pub fn clear_kept(&self) {
        self.lock_members().clear_kept();
    }

    /// Stop every running subagent, as StopAgent does for one. A background
    /// one's answer still arrives, saying it stopped early.
    pub fn stop_all(&self) {
        for name in self.running() {
            self.stop(&name);
        }
    }

    /// A handle that does not keep the hub alive: what a [`JobHub`](crate::JobHub)
    /// routes its notices through ([`JobHub::set_subagents`](crate::JobHub::set_subagents)),
    /// since the hub's own tools hold the job hub; and a test's parent that
    /// looks at its own hub.
    pub(crate) fn downgrade(&self) -> WeakHub {
        WeakHub(Arc::downgrade(&self.0))
    }
}

/// What the agent tools speak to.
#[async_trait]
impl AgentDirectory for SubagentHub {
    /// Agent: run a subagent for `from`. `cancel` is the caller's turn: a
    /// foreground agent stops with it.
    ///
    /// Cancel safe: dropping the future (a host's timeout or `select!`)
    /// while the parent's start runs forgets the member, its name free
    /// again; dropping it while a foreground member runs stops the member
    /// as `cancel` does, and its run still ends. A panic in the parent's
    /// start forgets it too. Either way its `max_concurrent` place comes back.
    ///
    /// # Errors
    ///
    /// An [`AgentError`] the model corrects: a cap ([`AgentError::TooDeep`],
    /// [`AgentError::TooMany`], [`AgentError::OverBudget`]), or the parent's
    /// refusal from [`start_member`](super::SubagentParent::start_member).
    async fn spawn(
        &self,
        from: &AgentRef,
        input: SpawnInput,
        cancel: &CancellationToken,
    ) -> Result<SpawnOutcome, AgentError> {
        self.start(from, input, cancel, None).await
    }

    /// EXPERIMENTAL: the Agent tool's spawn. In a durable run (`ctx` has
    /// a run key and records) whose members keep their runs (the member's
    /// deps have a run store), the member's start is recorded through the
    /// call's [`Recorder`](haest_core::run::Recorder) before it runs, and its
    /// turn is a durable run of its own under the call's run key and its
    /// name ([`RunKey::child`](haest_core::run::RunKey::child)). Run again
    /// after a stop ([`ToolContext::resumed_records`]), the call goes on with
    /// that member: the same name, its run going on where it stopped, or
    /// answering how it ended. Anywhere else, [`spawn`](Self::spawn).
    ///
    /// # Errors
    ///
    /// As [`spawn`](Self::spawn); and [`AgentError::Refused`] when the
    /// start could not be recorded: the member never ran.
    async fn spawn_in(
        &self,
        from: &AgentRef,
        input: SpawnInput,
        ctx: &ToolContext,
    ) -> Result<SpawnOutcome, AgentError> {
        let journal = Journal::of(ctx)?;
        self.start(from, input, ctx.cancel(), journal).await
    }

    /// Hand `message` to the agent it is for, main or a running subagent,
    /// and say what to tell its sender. A subagent reads it at its next
    /// step; one for main goes to the parent's
    /// [`Inbox::submit`](crate::Inbox::submit). The receiver reads who wrote
    /// above the text: SendMessage sends from
    /// [`Sender::Agent`](super::Sender::Agent), and a host lets the person
    /// write with [`Sender::Person`](super::Sender::Person).
    ///
    /// With [`SubagentCaps::resumes`] above 0, a message from main (or the
    /// person, who writes for main) to a subagent that ended, however it
    /// ended, resumes it instead: a new turn on its history, in the background,
    /// under a fresh round of the per-agent caps, or the message's
    /// [`budget`](AgentMessage::budget) fitted as main's spawn's is; its
    /// answer reaches main as a background answer does. One that ran before
    /// a restart is resumed only when the parent keeps
    /// [`sidechains`](super::SubagentParent::sidechains) and
    /// [`restore_ended`](Self::restore_ended) brought it back; at most 32 hold
    /// their history in memory at once (the oldest leaves it for disk, or,
    /// with none, is let go).
    ///
    /// Every delivery tells the parent
    /// ([`SubagentEvent::Message`](super::SubagentEvent::Message)); a
    /// subagent that has finished, or never ran here, refuses the message and
    /// nothing is told.
    ///
    /// # Errors
    ///
    /// [`AgentError::Finished`] or [`AgentError::UnknownAgent`], with who a
    /// message can reach now; for a resume, [`AgentError::ResumesUsedUp`],
    /// [`AgentError::TooMany`] or [`AgentError::OverBudget`], and
    /// [`AgentError::Refused`] when the sender is another subagent (only
    /// main may resume one).
    ///
    /// # Panics
    ///
    /// A resume outside a tokio runtime: its turn runs on a task of its own.
    fn deliver(&self, message: AgentMessage) -> Result<String, AgentError> {
        self.post(message)
    }

    /// StopAgent: stop the subagent `name`; false when it is not running.
    fn stop(&self, name: &str) -> bool {
        let mut members = self.lock_members();
        members.get_mut(name).is_some_and(|m| m.stop())
    }
}

/// The running subagents by name, and the caps.
impl fmt::Debug for SubagentHub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SubagentHub")
            .field("running", &self.running())
            .field("caps", &self.0.caps)
            .finish_non_exhaustive()
    }
}
