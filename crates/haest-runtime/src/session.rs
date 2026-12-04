//! The conversation behind a session (feature `session`): [`Runtime`] as
//! haest-session's [`Driven`], and [`HubUi`], a [`Ui`] that tells the
//! session's stream instead of a terminal.
//!
//! The session's driver runs the runtime's own turn loop: a person's text
//! through the mods' `prompt.submit` and [`Runtime::human_turn`]'s gate
//! (steered in, when a turn runs), each turn the inbox holds through
//! [`Runtime::next_agent_turn`] and [`Runtime::run`] (which steers what
//! reaches the inbox into the running turn and flushes the session file),
//! and [`Runtime::shut_down`] at the end.

use std::time::Duration;

use async_trait::async_trait;
use haest_core::{
    Agent, AgentControl, Effort, EventSink, Message, TurnOutcome,
    compaction::CompactionResult,
    error::BoxError,
    ledger::{Ledger, LedgerSnapshot},
    session::RewindError,
    task_board::{Task, TaskStatus},
};
use haest_mods::Mods;
use haest_session::{Driven, DrivenStatus, Hub, RewritePrompt, RewritePromptRef};
use haest_tools::{Job, JobStatus, SubagentEvent};
use haest_wire::{
    CompactTrigger, Inventory, JobEnd, JobInfo, Level, Outbound, Path, TaskInfo, TaskState,
};
use tokio_util::sync::CancellationToken;

use crate::{Runtime, Ui, ui::compacted_line};

/// The conversation's spend so far, from `agent`'s ledger: its US dollars,
/// and whether some of them are an estimate. None when the agent has no
/// ledger (one [`build`](crate::build) made always has). A resumed
/// session's spend includes what it cost before.
fn session_spend(agent: &Agent) -> Option<LedgerSnapshot> {
    agent.deps().shared().ledger().map(Ledger::snapshot)
}

/// The mods' `prompt.submit`, as the session driver's rewriter.
struct ModsPrompt(Mods);

#[async_trait]
impl RewritePrompt for ModsPrompt {
    async fn rewrite_prompt(&self, text: &str) -> String {
        self.0.rewrite_prompt(text).await
    }
}

/// The whole conversation as a session drives it. Each turn step is one of
/// the runtime's own methods, the ones a host without a session calls
/// ([`Runtime::human_turn`], [`Runtime::next_agent_turn`], [`Runtime::run`],
/// [`Runtime::shut_down`]): there is one turn loop, and the driver runs it.
/// The driver runs a person's text through the mods itself, so input
/// steered into a running turn is rewritten too.
#[async_trait]
impl<U: Ui + 'static> Driven for Runtime<U> {
    fn control(&self) -> AgentControl {
        self.agent().control()
    }

    /// Main's subagents and background jobs, reachable while a turn runs.
    fn aside(&self) -> Option<haest_session::AsideRef> {
        let aside = crate::aside::RuntimeAside {
            subagents: self.subagents.clone(),
            jobs: self.jobs.clone(),
        };
        Some(aside.into())
    }

    /// Main's agent as it stands, for side questions while a turn runs. The
    /// runtime keeps one agent for its life (`/clear` and a model switch
    /// change it in place), so the view taken at start stays current.
    fn view(&self) -> Option<haest_core::AgentView> {
        Some(self.agent().view())
    }

    /// [`Runtime::run`]: what reaches the inbox meanwhile is steered in, and
    /// the session file is flushed when it ends.
    async fn run(&mut self, input: &str, sink: &mut dyn EventSink) -> TurnOutcome {
        Runtime::run(self, input, sink).await
    }

    /// The mods' `prompt.submit` ([`Mods::rewrite_prompt`]), on a clone of
    /// the runtime's [`Mods`].
    fn rewriter(&self) -> Option<RewritePromptRef> {
        Some(ModsPrompt(self.mods.clone()).into())
    }

    /// [`Runtime::human_turn`] after its rewrite (the driver ran the
    /// [`rewriter`](Driven::rewriter)): what the gate held riding in ahead of
    /// the text, then [`Runtime::run`].
    async fn human_turn(&mut self, text: &str, sink: &mut dyn EventSink) -> TurnOutcome {
        let text = self.inbox.human(text);
        Runtime::run(self, &text, sink).await
    }

    /// [`Runtime::next_agent_turn`].
    fn next_agent_turn(&mut self) -> Option<String> {
        Runtime::next_agent_turn(self)
    }

    /// What the last turn left unread, and what reached the inbox since;
    /// None after a durable turn this process suspended, as
    /// [`Runtime::next_agent_turn`]: it rides in with the human's next turn.
    fn take_unread(&mut self) -> Option<String> {
        if self.turn_suspended() {
            return None;
        }
        let control = self.agent().control();
        self.inbox.take(&control)
    }

    /// The inbox's gate (the `max_agent_turns` setting).
    fn gate_agent(&mut self, text: String) -> Option<String> {
        self.inbox.agent_turn(&text)
    }

    /// The next arrival in the inbox, or (feature `durable`) the alarm of a
    /// turn that waits; never, once nothing can come.
    async fn arrival(&mut self) {
        self.next_arrival().await;
    }

    /// A subagent's answer is still due: between turns, a background one's;
    /// or a Code program's in the background ([`Runtime::background_code`]).
    /// None is after a durable turn this process suspended: no turn starts
    /// on an answer then, so a host that waits for them stops waiting.
    fn expecting(&self) -> bool {
        let programs = (self.background_code.as_ref()).is_some_and(|b| !b.idle());
        !self.turn_suspended() && (!self.subagents.idle() || programs)
    }

    /// Main's prompt cache's next tick ([`Agent::next_cache_tick`]).
    fn next_idle_tick(&self) -> Option<Duration> {
        Driven::next_idle_tick(self.agent())
    }

    /// Main's [`Agent::cache_tick`], as the `cache` setting says (keep it
    /// warm, or compact before it expires); a compaction is in the session
    /// file once it returns.
    async fn idle_tick(&mut self, cancel: &CancellationToken) {
        self.agent.cache_tick(cancel).await;
        self.hooks.flush().await;
    }

    fn history(&self) -> Vec<Message> {
        self.agent().history().to_vec()
    }

    /// The numbers their records were written under: None for a
    /// compaction's summary and a result made up for an interrupted call.
    /// A message whose record did not land still has the number it was
    /// queued under, which the file lacks: a rewind to it is refused
    /// `unknown_message` until the numbers are next read from the file (a
    /// resume, or a rewind that is made).
    fn numbers_of(&self, history: &[Message]) -> Vec<Option<u64>> {
        self.hooks().numbers_of(history)
    }

    fn status(&self) -> DrivenStatus {
        let spec = self.agent().model_spec();
        let spent = session_spend(self.agent());
        DrivenStatus {
            session: self.session_id(),
            model_spec: spec.to_string(),
            effort: self.agent().effort(),
            usd: spent.as_ref().map(|s| s.usd),
            usd_estimated: spent.is_some_and(|s| s.usd_estimated),
            messages: self.agent().history().len(),
            context: Some(self.agent().context_tokens()).filter(|n| *n > 0),
            window: Some(self.hooks().window(spec)),
            compact_at: self.hooks().compacts_at(spec),
            compactions: self.agent().compactions(),
            prefix: self.agent().prefix_tokens(),
            plan_mode: self.plan.is_on(),
        }
    }

    fn set_model_spec(&mut self, spec: &str) -> Result<(), BoxError> {
        Ok(Runtime::set_model_spec(self, spec)?)
    }

    /// The tools the model is offered now, the mods' commands, the skills
    /// and the MCP servers. The Agent tool here names no subagent kinds.
    fn inventory(&self) -> Inventory {
        crate::inventory::of(self)
    }

    /// For this process: the settings stay the record.
    fn set_compact_percent(&mut self, percent: u8) -> Result<(), BoxError> {
        Ok(self.hooks().compact_overrides().set_percent(percent)?)
    }

    /// For this process: the settings stay the record.
    fn set_idle_compact(&mut self, on: Option<bool>) -> Result<(), BoxError> {
        self.hooks().compact_overrides().set_idle(on);
        Ok(())
    }

    fn set_effort(&mut self, effort: Option<Effort>) {
        Runtime::set_effort(self, effort);
    }

    async fn clear(&mut self) -> Result<(), BoxError> {
        Ok(Runtime::clear(self).await?)
    }

    async fn rewind(&mut self, session: &str, number: u64) -> Result<u64, RewindError> {
        Runtime::rewind(self, session, number).await
    }

    /// [`Runtime::wake`] (feature `durable`); without it, refused as any
    /// [`Driven`] refuses: nothing waits.
    #[cfg(feature = "durable")]
    async fn wake(&mut self, event: &str, payload: serde_json::Value) -> Result<(), BoxError> {
        Ok(Runtime::wake(self, event, payload).await?)
    }

    /// [`Runtime::shut_down`]: nothing it started outlives it, and the
    /// session is on disk. A host that tells the human what stopped calls
    /// it first (through the session's `with`); this finds nothing left.
    async fn close(&mut self) {
        self.shut_down().await;
    }
}

/// A [`Ui`] that tells the session's stream: every line a `notice` frame, an
/// arrival one too, and a subagent's life as frames under its path
/// ([`subagent_frame`]). For a host with no terminal of its own (a child
/// driven over stdio, a service); a host with one publishes the same way
/// from its own `Ui` and renders the stream.
///
/// Make it from the [`Hub`] before the build, so what the build says is in
/// the stream.
///
/// # Examples
///
/// A conversation over a host's own files, driven through a session: the
/// [`Hub`] first, so what the build says is already in the stream; the
/// approvals put to whoever drives it. Nothing here calls a model.
///
/// ```
/// use haest_core::fs::MemFs;
/// use haest_runtime::{BuildOptions, HubUi, RuntimeInputs, World, build};
/// use haest_session::{Body, Hub, SessionPrompter, start};
/// use haest_settings::{BuiltinTools, Settings};
/// use haest_wire::{Outbound, State};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_core::error::BoxError> {
/// let hub = Hub::new("run-1");
/// let mut watcher = hub.subscribe(0);
///
/// let settings = Settings {
///     tools: BuiltinTools { read: true, ..BuiltinTools::NONE },
///     data_dir: "/data".into(),
///     ..Settings::bare("/work", "/home/me")
/// };
/// let inputs = RuntimeInputs::new(settings, World::files(MemFs::new()))
///     .with_keys(|name: &str| (name == "OPENROUTER_API_KEY").then(|| "sk-or-example".to_string()));
/// let ui = HubUi::new(hub.clone());
/// let rt = build(inputs, ui, SessionPrompter::new(hub.clone()), BuildOptions::default()).await?;
/// let id = rt.session_id();
///
/// let session = start(rt, hub);
/// let now = session.snapshot().await?;
/// assert_eq!((now.state, now.session.as_str()), (State::Idle, id.as_str()));
///
/// // The watcher saw the session start; closing it shuts the conversation down.
/// let first = watcher.recv().await.ok_or("the stream ended")?;
/// assert!(matches!(&first.body, Body::Wire(Outbound::Status(_))));
/// session.close().await;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct HubUi {
    hub: Hub,
}

impl HubUi {
    /// Lines into `hub`.
    pub fn new(hub: Hub) -> Self {
        Self { hub }
    }

    /// The stream the lines go into: a host's own `Ui` over this one
    /// publishes its other frames there.
    pub fn hub(&self) -> &Hub {
        &self.hub
    }
}

impl Ui for HubUi {
    fn info(&self, text: &str) {
        self.hub.notice(Level::Info, text);
    }

    fn warn(&self, text: &str) {
        self.hub.notice(Level::Warning, text);
    }

    fn error(&self, text: &str) {
        self.hub.notice(Level::Error, text);
    }

    /// The stream's `compacted` frame for a program, then the human's line
    /// (every reader that shows notices shows it, as before the frame).
    fn compacted(&self, result: &CompactionResult, manual: bool) {
        let trigger = if manual {
            CompactTrigger::Manual
        } else {
            CompactTrigger::Auto
        };
        let frame = Outbound::Compacted {
            trigger,
            kept: result.kept as u64,
            summary: result.summary.clone(),
            context_before: Some(result.context_before).filter(|n| *n > 0),
            context_after: Some(result.context_after).filter(|n| *n > 0),
        };
        self.hub.publish(Path::main(), frame);
        self.info(&compacted_line(result));
    }

    fn subagent(&self, id: &str, event: &SubagentEvent) {
        subagent_frame(&self.hub, id, event);
    }

    fn jobs_running(&self, jobs: &[Job]) {
        let running = jobs
            .iter()
            .map(|j| JobInfo::new(&j.id, &j.command, &j.description))
            .collect();
        self.hub.publish(Path::main(), Outbound::Jobs { running });
    }

    fn job_output(&self, job: &Job, text: &str) {
        let frame = Outbound::JobOutput {
            job: job.id.clone(),
            text: text.to_string(),
        };
        self.hub.publish(Path::main(), frame);
    }

    fn job_ended(&self, job: &Job) {
        let how = match job.status {
            JobStatus::Killed => JobEnd::Killed,
            JobStatus::Expired => JobEnd::Expired,
            JobStatus::Lost => JobEnd::Lost,
            _ => JobEnd::Exited,
        };
        let frame = Outbound::JobEnded {
            job: job.id.clone(),
            how,
            code: job.exit_code,
        };
        self.hub.publish(Path::main(), frame);
    }

    fn tasks(&self, tasks: &[Task]) {
        let tasks = tasks.iter().map(task_info).collect();
        self.hub.publish(Path::main(), Outbound::Tasks { tasks });
    }
}

/// A task as the stream carries it.
fn task_info(t: &Task) -> TaskInfo {
    let status = match t.status {
        TaskStatus::Pending => TaskState::Pending,
        TaskStatus::InProgress => TaskState::InProgress,
        TaskStatus::Completed => TaskState::Completed,
    };
    let mut info = TaskInfo::new(&t.id, &t.subject, status);
    info.active_form.clone_from(&t.active_form);
    info.description.clone_from(&t.description);
    info.blocked_by.clone_from(&t.blocked_by);
    info.owner.clone_from(&t.owner);
    info
}

/// A subagent's event as the stream carries it, under `["main", id]`:
/// `subagent_started`, each of its loop events, `subagent_stopped`. Returns
/// the frame's seq; None for what the wire has no frame for yet (a Code
/// tool's inner calls).
///
/// ```
/// use haest_core::LoopEvent;
/// use haest_runtime::subagent_frame;
/// use haest_session::{Body, Hub};
/// use haest_tools::SubagentEvent;
/// use haest_wire::{Outbound, Path};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_core::error::BoxError> {
/// let hub = Hub::new("s1");
/// let mut sub = hub.subscribe(0);
/// let started = SubagentEvent::Started {
///     name: "reader".into(),
///     parent: "main".into(),
///     description: "read the docs".into(),
/// };
/// subagent_frame(&hub, "a1", &started);
/// subagent_frame(&hub, "a1", &SubagentEvent::Loop(LoopEvent::TextDelta { text: "hi".into() }));
///
/// let first = sub.recv().await.ok_or("the stream ended")?;
/// assert_eq!(first.path, Path::subagent("a1"));
/// assert!(matches!(&first.body, Body::Wire(Outbound::SubagentStarted { name, .. }) if name == "reader"));
/// let next = sub.recv().await.ok_or("the stream ended")?;
/// assert!(matches!(next.body, Body::Loop(LoopEvent::TextDelta { .. })));
/// # Ok(())
/// # }
/// ```
pub fn subagent_frame(hub: &Hub, id: &str, event: &SubagentEvent) -> Option<u64> {
    let path = Path::subagent(id);
    let seq = match event {
        SubagentEvent::Started {
            name,
            parent,
            description,
        } => {
            let frame = Outbound::SubagentStarted {
                name: name.clone(),
                parent: parent.clone(),
                description: description.clone(),
            };
            hub.publish(path, frame)
        }
        SubagentEvent::Loop(ev) => hub.publish(path, ev.clone()),
        SubagentEvent::Stopped { ok } => hub.publish(path, Outbound::SubagentStopped { ok: *ok }),
        // Inner calls, messages between agents and any later kind stay off the wire.
        _ => return None,
    };
    Some(seq)
}
