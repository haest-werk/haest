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
    AgentControl, Effort, EventSink, InputPart, Message, TurnInput, TurnOutcome,
    compaction::CompactionResult, error::BoxError, session::RewindError, task_board::Task,
};
use haest_mods::Mods;
use haest_session::{Driven, DrivenStatus, Hub, RewritePrompt, RewritePromptRef};
use haest_settings::QueuedInput;
use haest_tools::{Job, JobStatus, SubagentEvent};
use haest_wire::{
    AutomationInfo, Commands, CompactTrigger, Compacted, Inventory, JobEnd, JobEnded, JobInfo,
    Level, Outbound, Path, SubagentStarted, TaskInfo, TaskState,
};
use tokio_util::sync::CancellationToken;

use crate::{AutomationState, Runtime, Ui, inbox::whose_part, ui::compacted_line};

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
    async fn run(&mut self, input: TurnInput, sink: &mut dyn EventSink) -> TurnOutcome {
        Runtime::run(self, input, sink).await
    }

    /// The mods' `prompt.submit` ([`Mods::rewrite_prompt`]), on a clone of
    /// the runtime's [`Mods`].
    fn rewriter(&self) -> Option<RewritePromptRef> {
        Some(ModsPrompt(self.mods.clone()).into())
    }

    /// [`Runtime::human_turn`] after its rewrite (the driver ran the
    /// [`rewriter`](Driven::rewriter)): what the gate held riding in ahead of
    /// the text, then [`Runtime::run`]. A durable turn the person stopped
    /// before `text` ran says so ([`TurnOutcome::input_unread`]), for the
    /// driver to give it back; what the gate held is held again, as it was.
    async fn human_turn(&mut self, text: &str, sink: &mut dyn EventSink) -> TurnOutcome {
        let input = self.inbox.human_input(text);
        self.run_input(input, sink).await
    }

    /// [`Runtime::next_agent_turn`].
    fn next_agent_turn(&mut self) -> Option<TurnInput> {
        Runtime::next_agent_turn(self)
    }

    /// What the last turn left unread, and what reached the inbox since;
    /// None after a durable turn this process suspended, as
    /// [`Runtime::next_agent_turn`]: it rides in with the human's next turn.
    fn take_unread(&mut self) -> Option<TurnInput> {
        if self.turn_suspended() {
            return None;
        }
        let control = self.agent().control();
        self.inbox.take(&control)
    }

    /// What the last turn left unread, and what waits in the inbox
    /// ([`InboxQueue::waiting`](crate::InboxQueue::waiting)): what
    /// [`take_unread`](Driven::take_unread) takes, a suspended durable turn
    /// or not; and what the inbox's gate holds until the human posts
    /// (`max_agent_turns`), which closing would drop as well (review B1).
    fn waiting(&self) -> usize {
        self.agent().control().queued() + self.inbox.waiting() + self.inbox.held()
    }

    /// What the inbox's gate holds until the human posts (`max_agent_turns`).
    fn held(&self) -> usize {
        self.inbox.held()
    }

    /// As the `queued_input` setting says: `steer` takes input sent during
    /// a turn into it, `after_turn` has it wait for a turn of its own.
    fn steers_input(&self) -> bool {
        matches!(self.hooks().settings().queued_input, QueuedInput::Steer)
    }

    /// The inbox's gate (the `max_agent_turns` setting).
    fn gate_agent(&mut self, input: TurnInput) -> Option<TurnInput> {
        self.inbox.agent_turn(input)
    }

    /// As between turns: a message that reads like the human's ANVIL
    /// answer opens with a line that says it is not theirs.
    fn mark_agent_steer(text: String) -> InputPart {
        whose_part(text.into())
    }

    /// The next arrival in the inbox, or (feature `durable`) the alarm of a
    /// turn that waits; never, once nothing can come.
    async fn arrival(&mut self) {
        self.next_arrival().await;
    }

    /// An answer is still due (hooks/wakers.rs `due`): a subagent's
    /// (between turns, a background one's), a Code program's in the
    /// background ([`Runtime::background_code`]), a Monitor's lines and
    /// end, a yielded Bash call's end, or an automation that says it holds
    /// the host (`hold: true`); never the end of a job started
    /// with `run_in_background`, which may never come (a server). None is
    /// after a durable turn this process suspended: no turn starts on an
    /// answer then, so a host that waits for them stops waiting.
    fn expecting(&self) -> bool {
        let (jobs, code) = (self.jobs.as_ref(), self.background_code.as_ref());
        let loops = self.loops.as_ref();
        #[cfg(feature = "automations")]
        let held = (self.automations.as_ref()).is_some_and(crate::automations::Automations::holds);
        #[cfg(not(feature = "automations"))]
        let held = false;
        !self.turn_suspended() && (held || crate::hooks::due(&self.subagents, jobs, code, loops))
    }

    /// The sooner of main's prompt cache's next tick
    /// ([`Agent::next_cache_tick`](haest_core::Agent::next_cache_tick)) and
    /// a loop's next run.
    fn next_idle_tick(&self) -> Option<Duration> {
        let cache = Driven::next_idle_tick(self.agent());
        let run = (self.loops.as_ref())
            .and_then(crate::loops::LoopHub::next_due_in)
            .map(Duration::from_millis);
        cache.into_iter().chain(run).min()
    }

    /// The loops' runs that are due go into the inbox, a turn each (the
    /// `loops` setting); then, unless a loop's run was what came
    /// sooner, main's [`Agent::cache_tick`](haest_core::Agent::cache_tick),
    /// as the `cache` setting says (keep it warm, or compact before it
    /// expires); a compaction is in the session file once it returns.
    async fn idle_tick(&mut self, cancel: &CancellationToken) {
        let cache = Driven::next_idle_tick(self.agent());
        let run = (self.loops.as_ref()).and_then(crate::loops::LoopHub::next_due_in);
        self.fire_loops();
        let loop_first =
            run.is_some_and(|run| cache.is_none_or(|c| u128::from(run) < c.as_millis()));
        if !loop_first {
            self.agent.cache_tick(cancel).await;
            self.hooks.flush().await;
        }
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

    /// The agent's own status (its model, spend, history and context; a
    /// resumed session's spend includes what it cost before), with what the
    /// runtime knows better: its session file, the window and mark its
    /// compaction measures by, and plan mode.
    fn status(&self) -> DrivenStatus {
        let spec = self.agent().model_spec();
        let mut status = Driven::status(self.agent());
        status.session = self.session_id();
        status.window = Some(self.hooks().window(spec));
        status.compact_at = self.hooks().compacts_at(spec);
        status.plan_mode = self.plan.is_on();
        status
    }

    fn set_model_spec(&mut self, spec: &str) -> Result<(), BoxError> {
        Runtime::set_model_spec(self, spec)?;
        Ok(())
    }

    /// What it has to offer ([`Inventory`] lists the parts), told without
    /// building a provider or asking for a key. The Agent tool here names
    /// no subagent kinds.
    fn inventory(&self) -> Inventory {
        crate::inventory::of(self)
    }

    /// The slash commands and skills it answers, with what each says of
    /// itself ([`Commands`] lists the parts).
    fn commands(&self) -> Commands {
        crate::command_list::of(self)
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
        let mut frame = Compacted::new(trigger, result.kept as u64, result.summary.clone());
        frame.context_before = Some(result.context_before).filter(|n| *n > 0);
        frame.context_after = Some(result.context_after).filter(|n| *n > 0);
        self.hub.publish(Path::main(), Outbound::Compacted(frame));
        self.info(&compacted_line(result));
    }

    /// The stream's status says the conversation compacts
    /// ([`Hub::set_compacting`]).
    fn compacting(&self, on: bool) {
        self.hub.set_compacting(on);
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
            // Killed at its own timeout is killed, its kill's code beside it.
            JobStatus::Killed | JobStatus::TimedOut => JobEnd::Killed,
            JobStatus::Expired => JobEnd::Expired,
            JobStatus::Lost => JobEnd::Lost,
            // Exited, and a status a later haest-tools adds (a job's end
            // is never Running).
            _ => JobEnd::Exited,
        };
        let mut frame = JobEnded::new(job.id.clone(), how);
        frame.code = job.exit_code;
        self.hub.publish(Path::main(), Outbound::JobEnded(frame));
    }

    fn automations(&self, all: &[AutomationState]) {
        let all = all.iter().map(automation_info).collect();
        self.hub
            .publish(Path::main(), Outbound::Automations { all });
    }

    fn tasks(&self, tasks: &[Task]) {
        let tasks = tasks.iter().map(task_info).collect();
        self.hub.publish(Path::main(), Outbound::Tasks { tasks });
    }
}

/// An automation as the stream carries it.
fn automation_info(at: &AutomationState) -> AutomationInfo {
    let mut info = AutomationInfo::new(&at.name);
    info.description.clone_from(&at.description);
    info.paused = at.paused;
    info.running = at.running as u64;
    info.runs = at.runs;
    info.next = at.next;
    info
}

/// A task as the stream carries it. Its status is the same word on the
/// stream as on the board, so a newer haest's (`TaskStatus::Unknown`) goes
/// out as written: a watcher never shows it as a to-do.
fn task_info(t: &Task) -> TaskInfo {
    let status = TaskState::from_word(t.status.as_str());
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
/// assert!(matches!(&first.body, Body::Wire(Outbound::SubagentStarted(s)) if s.name == "reader"));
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
            let frame = SubagentStarted::new(name, parent, description);
            hub.publish(path, Outbound::SubagentStarted(frame))
        }
        SubagentEvent::Loop(ev) => hub.publish(path, ev.clone()),
        SubagentEvent::Stopped { ok } => hub.publish(path, Outbound::SubagentStopped { ok: *ok }),
        // Inner calls, messages between agents and any later kind stay off the wire.
        _ => return None,
    };
    Some(seq)
}
