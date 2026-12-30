//! What the default hub needs from the conversation it serves (the subagents'
//! parent): its deps, tools and system prompt to build a subagent from, and
//! where the subagents' activity goes.

use async_trait::async_trait;
use haest_core::{
    SharedDeps, ToolRef, ToolSourceRef, Tools,
    provider::{Effort, ProviderRequestShape},
};
use tokio_util::sync::CancellationToken;

use super::{
    AgentError, AgentToolOptions, Member, MemberStart, Sidechains, SubagentEvent, subagent_note,
};
use crate::inbox::Inbox;

haest_core::plug_ref! {
    /// A [`SubagentParent`], shared: what [`SubagentHub::new`](super::SubagentHub::new)
    /// takes. Built from the parent itself, or from an `Arc` of one the host
    /// keeps too.
    pub struct SubagentParentRef(dyn SubagentParent);
}

/// Whether a subagent's system prompt carries the instruction files
/// (`AGENTS.md`, `CLAUDE.md`) the `context` setting names: what the hub tells
/// [`SubagentParent::system_prompt`] (T157, the Agent tool's `omit_context`).
///
/// ```
/// use haest_tools::InstructionFiles;
///
/// assert_eq!(InstructionFiles::default(), InstructionFiles::Keep);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum InstructionFiles {
    /// The files are in the prompt, as they are in main's.
    #[default]
    Keep,
    /// The files are left out and everything else stays: the subagent takes
    /// all it needs from its brief.
    Omit,
}

/// The human's own cap on one subagent's spend
/// ([`SubagentParent::subagent_usd`]). Above 0 it is a ceiling: no `budget`
/// the model asks for goes over it, whatever `subagent_budgets` says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HumanUsd {
    /// USD; 0 = no cap.
    pub usd: f64,
    /// It ends by itself.
    pub temporary: bool,
}

/// The parent conversation's side of the default hub
/// ([`SubagentHub`](super::SubagentHub)): what a subagent is built from, and
/// where its activity goes.
/// [`Inbox::submit`] takes a message for main (SendMessage, the person), and
/// [`Inbox::submit_answer`] a background answer for main (main started it, or
/// its starter has finished).
///
/// [`SubagentHub`](super::SubagentHub)'s docs implement one.
#[async_trait]
pub trait SubagentParent: Inbox {
    /// What every agent of the conversation runs on: a subagent shares its
    /// models, cwd, workspace, spill dir, ledger, web search and hooks. Its
    /// tools, prompt and turn caps are its own, and it neither persists its
    /// messages nor compacts.
    fn deps(&self) -> SharedDeps;
    /// The tools every agent starts from (no agent tools): the hub drops the
    /// conversation-only ones (the task list) and adds the agent's own agent tools.
    fn base_tools(&self) -> Tools;
    /// The system prompt for an agent on `model_spec` with `tools`; the hub
    /// appends the subagent note. Built again before every model call.
    /// `files` is the subagent's choice
    /// ([`SpawnInput::omit_context`](super::SpawnInput::omit_context), T157):
    /// [`Omit`](InstructionFiles::Omit) leaves the instruction files out and
    /// keeps everything else; a host that puts none in its prompt ignores it.
    async fn system_prompt(
        &self,
        model_spec: &str,
        tools: &[ToolRef],
        files: InstructionFiles,
    ) -> String;
    /// The provider wire shape for that agent's next call. Default: the
    /// provider's normal shape; a host whose prompt supplies one overrides
    /// it with the same object that builds [`system_prompt`](Self::system_prompt).
    async fn request_shape(
        &self,
        _model_spec: &str,
        _tools: &[ToolRef],
        _files: InstructionFiles,
        _effort: Option<Effort>,
    ) -> ProviderRequestShape {
        ProviderRequestShape::default()
    }
    /// What a subagent runs on when its call names no model, and the effort
    /// it runs at: the conversation's own, or a model the host picks for
    /// subagents (haest-runtime's `subagent_model` setting).
    fn default_model(&self) -> (String, Option<Effort>);
    /// What the Agent tool of every agent here offers the model: the host's
    /// kinds of subagent (`subagent_type`) and the `model` parameter's text.
    /// Default: no kinds, haest's own text.
    fn agent_tool_options(&self) -> AgentToolOptions {
        AgentToolOptions::default()
    }
    /// The background jobs TaskStop stops beside subagents: the hub
    /// always offers TaskStop over itself, and over these jobs when the
    /// parent has them. Default: none (subagents only).
    fn jobs(&self) -> Option<crate::jobs::JobHub> {
        None
    }
    /// What the human lets one subagent spend, in place of the hub's
    /// [`SubagentCaps::usd`](haest_core::caps::SubagentCaps::usd). One already
    /// running keeps the cap it started under, but one started under a
    /// temporary cap is asked again at each step. Default: None, the hub's.
    fn subagent_usd(&self) -> Option<HumanUsd> {
        None
    }
    /// Where the histories of subagents that ended are kept on disk
    /// ([`Sidechains`]), asked at each turn's end: a message from main then
    /// resumes one after a restart too ([`SubagentHub::restore_ended`](super::SubagentHub::restore_ended)),
    /// and one pushed out of memory by newer ones is not lost. Used only
    /// while [`subagent_resumes`](haest_core::caps::SubagentCaps::resumes)
    /// is above 0. Default: none (ended subagents are kept in memory, in this
    /// process only).
    fn sidechains(&self) -> Option<Sidechains> {
        None
    }
    /// The tools a subagent of `subagent_type` starts from: one of the kinds in
    /// [`agent_tool_options`](Self::agent_tool_options) (the call's, else the
    /// default kind), None when the host has none. The hub drops the
    /// conversation-only ones and adds the agent's own agent tools, as for
    /// [`base_tools`](Self::base_tools). Default: `base_tools`, whatever the kind.
    fn subagent_tools(&self, subagent_type: Option<&str>) -> Tools {
        let _ = subagent_type;
        self.base_tools()
    }
    /// Whether a subagent of `subagent_type` gets agent tools of its own
    /// (Agent, SendMessage, TaskStop). False for a kind that may do less than
    /// others: one it started or told to would do the rest for it. Default:
    /// true.
    fn has_agent_tools(&self, subagent_type: Option<&str>) -> bool {
        let _ = subagent_type;
        true
    }
    /// Where an agent's tool list goes through (deferral); default: as it is.
    fn tool_source(&self, tools: Tools) -> ToolSourceRef {
        tools.into()
    }
    /// The running set changed: the ids of every subagent running now, for
    /// the host's roster. An id (`haest-<name>-<hub>`) is unique across hubs;
    /// a name only within one. One call at a time, and never an older set
    /// after a newer one: the changes made while one call runs are handed
    /// over next as one, the newest. So the last set it hears is the hub's,
    /// and a subagent that started and stopped while one call ran may be in
    /// no set ([`on_subagent`](Self::on_subagent) still names it).
    fn on_activity(&self, _ids: &[String]) {}
    /// One subagent's activity, keyed by its id.
    fn on_subagent(&self, _id: &str, _event: SubagentEvent) {}
    /// A member is about to start, before its loop exists: run it in this
    /// process as the hub would (the default, [`Member::in_process`]), run it
    /// on a run of the host's own ([`Member::new`] over a
    /// [`MemberRun`](super::MemberRun): its model, caps, deps, and its end),
    /// or refuse.
    ///
    /// An `Err` is the spawn's refusal, as the model reads it
    /// ([`AgentError::Refused`] for a reason of the host's own): the member
    /// never ran, its name is free again and no end follows. Its name already
    /// counts toward `max_concurrent` while this runs. `cancel` is the caller's
    /// turn: when it fires, stop whatever the start began and refuse. The hub
    /// never drops a start half done.
    ///
    /// With [`SubagentCaps::resumes`](haest_core::caps::SubagentCaps::resumes)
    /// above 0, a member whose turn ended is started again here when
    /// main resumes it: the same `name` and `id`, `parent` main, a
    /// background start whose brief is main's message, `model_spec` the
    /// model it ran on, and fresh caps (or the message's budget). It comes
    /// only after its last run's [`end`](super::MemberRun::end) returned, so
    /// a host never has two runs of one member open. An `Err` (or a panic)
    /// then refuses that resume alone: main reads why, the member stays
    /// resumable, and its name stays taken. `cancel` is the member's own
    /// stop there, as main's turn may be over.
    ///
    /// # Examples
    ///
    /// A parent that refuses deploys and hears every end.
    ///
    /// ```
    /// use std::sync::mpsc;
    ///
    /// use async_trait::async_trait;
    /// use haest_core::{
    ///     SharedDeps, ToolRef, Tools,
    ///     caps::SubagentCaps,
    ///     provider::Effort,
    ///     testing::{ScriptedProvider, text_answer},
    ///     workspace::ShutWorkspace,
    /// };
    /// use haest_tools::{
    ///     AgentDirectory, AgentError, AgentRef, Ending, Inbox, InstructionFiles, Member, MemberEnd,
    ///     MemberRun, MemberStart, SpawnInput, SubagentHub, SubagentParent,
    /// };
    /// use tokio_util::sync::CancellationToken;
    ///
    /// struct Parent {
    ///     provider: ScriptedProvider,
    ///     ended: mpsc::Sender<(String, Ending)>,
    /// }
    ///
    /// struct Logged {
    ///     name: String,
    ///     ended: mpsc::Sender<(String, Ending)>,
    /// }
    ///
    /// #[async_trait]
    /// impl MemberRun for Logged {
    ///     async fn end(self: Box<Self>, end: MemberEnd) {
    ///         let _ = self.ended.send((self.name.clone(), end.ending));
    ///     }
    /// }
    ///
    /// impl Inbox for Parent {
    ///     fn submit(&self, _text: String) {}
    /// }
    ///
    /// #[async_trait]
    /// impl SubagentParent for Parent {
    ///     fn deps(&self) -> SharedDeps {
    ///         SharedDeps::new(self.provider.resolver(), "/", ShutWorkspace)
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
    ///     async fn start_member(
    ///         &self,
    ///         start: &MemberStart,
    ///         _cancel: &CancellationToken,
    ///     ) -> Result<Member, AgentError> {
    ///         if start.input.description.contains("deploy") {
    ///             return Err(AgentError::Refused("helpers do not deploy".into()));
    ///         }
    ///         Ok(Member::new(Logged { name: start.name.clone(), ended: self.ended.clone() }))
    ///     }
    /// }
    ///
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), haest_core::error::BoxError> {
    /// let (ended, ends) = mpsc::channel();
    /// let parent = Parent { provider: ScriptedProvider::new([text_answer("3 files")]), ended };
    /// let hub = SubagentHub::new(parent, SubagentCaps::default());
    /// let ask = |description: &str| SpawnInput::new("Go.").with_description(description);
    /// let turn = CancellationToken::new();
    ///
    /// let refused = hub.spawn(&AgentRef::main(), ask("deploy it"), &turn).await;
    /// assert!(matches!(refused, Err(AgentError::Refused(_))));
    ///
    /// let out = hub.spawn(&AgentRef::main(), ask("count files"), &turn).await?;
    /// assert_eq!(out.text, "3 files");
    /// let ended: Vec<_> = ends.try_iter().collect();
    /// assert_eq!(ended, [("count-files-2".to_string(), Ending::Answered)]);
    /// # Ok(())
    /// # }
    /// ```
    async fn start_member(
        &self,
        start: &MemberStart,
        cancel: &CancellationToken,
    ) -> Result<Member, AgentError> {
        let _ = (start, cancel);
        Ok(Member::in_process())
    }
    /// The note the hub appends to a member's system prompt: who it is, who
    /// reads its answer, its caps, how to talk to other agents. `member` is the
    /// member as it runs: its run's model spec and caps where the run names
    /// them ([`MemberRun::model_spec`](super::MemberRun::model_spec),
    /// [`MemberRun::caps`](super::MemberRun::caps)), its kind in
    /// `input.subagent_type`. Default: haest's ([`subagent_note`]).
    ///
    /// # Examples
    ///
    /// A parent whose members hear about the person they work for.
    ///
    /// ```
    /// use async_trait::async_trait;
    /// use haest_core::{
    ///     SharedDeps, ToolRef, Tools,
    ///     caps::SubagentCaps,
    ///     provider::Effort,
    ///     testing::{ScriptedProvider, text_answer},
    ///     workspace::ShutWorkspace,
    /// };
    /// use haest_tools::{
    ///     AgentDirectory, AgentRef, Inbox, InstructionFiles, MemberStart, SpawnInput, SubagentHub,
    ///     SubagentParent,
    /// };
    /// use tokio_util::sync::CancellationToken;
    ///
    /// struct Parent(ScriptedProvider);
    ///
    /// impl Inbox for Parent {
    ///     fn submit(&self, _text: String) {}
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
    ///         "You help a person.".into()
    ///     }
    ///     fn default_model(&self) -> (String, Option<Effort>) {
    ///         ("scripted:m".into(), None)
    ///     }
    ///     fn subagent_note(&self, member: &MemberStart) -> String {
    ///         let usd = member.caps.usd;
    ///         format!("You are {}, for {}. The person may write to you. Spend at most ${usd}.", member.name, member.parent)
    ///     }
    /// }
    ///
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), haest_core::error::BoxError> {
    /// let provider = ScriptedProvider::new([text_answer("done")]);
    /// let caps = SubagentCaps { usd: 0.5, ..SubagentCaps::default() };
    /// let hub = SubagentHub::new(Parent(provider.clone()), caps);
    /// let input = SpawnInput::new("Tidy up.").with_description("tidy");
    /// hub.spawn(&AgentRef::main(), input, &CancellationToken::new()).await?;
    /// let system = &provider.requests()[0].system;
    /// assert_eq!(system, "You help a person.\n\nYou are tidy-1, for main. The person may write to you. Spend at most $0.5.");
    /// # Ok(())
    /// # }
    /// ```
    fn subagent_note(&self, member: &MemberStart) -> String {
        subagent_note(member)
    }
}
