//! The hub tests' host: a parent that records what the hub tells it (the
//! running set, every event, every message, what reaches main and how) and
//! may implement the hooks a host can (kinds, member runs, its own note).

use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};

use async_trait::async_trait;
use haest_core::{
    ClockRef, LoopEvent, SharedDeps, ToolRef, Tools,
    ledger::Ledger,
    provider::{Effort, ProviderRef},
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput},
};
use serde_json::Value;
use tokio::{sync::mpsc::UnboundedSender, time::Instant};

use super::{lifecycle::Lifecycle, script::Roles};
use crate::{
    GlobTool,
    agents::{
        AgentError, AgentMessage, AgentToolOptions, InstructionFiles, Member, MemberStart, Sender,
        Sidechains, SubagentEvent, SubagentParent, SubagentTypes, hub::WeakHub, subagent_note,
    },
    inbox::Inbox,
    testkit::TestWorkspace,
};

/// A tool only main may have.
struct TaskCreate;

#[async_trait]
impl Tool for TaskCreate {
    fn name(&self) -> &str {
        "TaskCreate"
    }
    fn description(&self) -> String {
        "x".into()
    }
    fn parameters(&self) -> Value {
        serde_json::json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "task.create"
    }
    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text("ok"))
    }
}

/// What the parent's prompt says when it was asked to leave the instruction
/// files out (its prompt has no files, so the line stands for them).
pub(super) const OMITTED: &str = "\n- Instruction files: left out";

/// What reached main, and through which door of its inbox.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ForMain {
    /// [`Inbox::submit`]: a message.
    Message(String),
    /// [`Inbox::submit_answer`]: a background answer.
    Answer(String),
}

/// One [`SubagentEvent::Message`] as the parent heard it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Heard {
    /// The id it was keyed by.
    pub id: String,
    pub from: Sender,
    pub to: String,
    pub text: String,
}

/// What the host does beyond haest's defaults.
#[derive(Default)]
pub(super) struct Host {
    /// Its kinds of subagent: `explore` (no tools of its own, the default)
    /// and `general` (the base tools); None = no kinds.
    pub kinds: Option<SubagentTypes>,
    /// What it does at a member's start; None = haest's default.
    pub lifecycle: Option<Arc<Lifecycle>>,
    /// Its own note for a member; None = haest's.
    pub note: Option<fn(&MemberStart) -> String>,
    /// Its `on_subagent` panics on a member's loop event (a host bug).
    pub panic_on_loop: bool,
    /// How many times a typed answer is asked again; None = haest's.
    pub schema_retries: Option<usize>,
    /// Its subagents' tools when no kind is named; None = the base tools.
    pub sub_tools: Option<Tools>,
    /// The model its subagents run on; None = the subagents' script.
    pub sub_model: Option<ProviderRef>,
    /// Where its ended subagents are kept on disk; None = nowhere.
    pub sidechains: Option<Sidechains>,
}

pub(super) struct FakeParent {
    pub provider: Arc<Roles>,
    pub ws: Arc<TestWorkspace>,
    pub ledger: Ledger,
    pub tx: UnboundedSender<String>,
    pub activity: Mutex<Vec<usize>>,
    /// Set by a test: `on_activity` holds the next set it hears until the
    /// test lets go.
    pub activity_gate: Mutex<Option<ActivityGate>>,
    /// (agent id, event kind) in order.
    pub events: Mutex<Vec<(String, &'static str)>>,
    pub heard: Mutex<Vec<Heard>>,
    /// Everything that reached main's inbox, in order; all of it also runs
    /// as main's turns ([`super::support::Rig::settle`]).
    pub for_main: Mutex<Vec<ForMain>>,
    /// The hub over this parent, to look at as an answer lands.
    pub hub: OnceLock<WeakHub>,
    /// Whether the hub called itself idle as each answer landed.
    pub idle_at_answer: Mutex<Vec<bool>>,
    pub host: Host,
    /// What a test changes in the conversation's deps
    /// ([`super::support::Rig::adjust`]).
    pub adjust: Mutex<Option<Box<Adjust>>>,
    /// The host's wall clock: one that follows tokio's paused time
    /// ([`wall_clock`]), so a test on paused time reads no real millisecond
    /// on it (T154 review 3 RS1).
    pub clock: ClockRef,
}

/// A host's wall clock: tokio's paused time since `start`, plus `slept`
/// milliseconds the machine slept, which stop `Instant` (macOS, Linux) but
/// not the wall clock (RS-INT-14).
pub(super) fn wall_clock(
    start: Instant,
    slept: &Arc<AtomicU64>,
) -> impl Fn() -> u64 + Send + Sync + 'static {
    let slept = slept.clone();
    move || {
        let since = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        1_000_000_000 + since + slept.load(Ordering::SeqCst)
    }
}

type Adjust = dyn Fn(SharedDeps) -> SharedDeps + Send + Sync;

/// A host slow with one running set (it renders, it takes a lock of its
/// own): it sends the set on `entered`, then waits for `go` (or its drop,
/// when the test fails).
pub(super) struct ActivityGate {
    pub entered: std::sync::mpsc::Sender<Vec<String>>,
    pub go: std::sync::mpsc::Receiver<()>,
}

/// The kinds a host with kinds has: `explore` (the default) and `general`.
pub(super) fn explore_or_general() -> SubagentTypes {
    SubagentTypes::new("explore")
        .with_kinds(["explore", "general"])
        .with_description("explore only looks")
}

impl Inbox for FakeParent {
    fn submit(&self, text: String) {
        self.for_main
            .lock()
            .unwrap()
            .push(ForMain::Message(text.clone()));
        let _ = self.tx.send(text);
    }
    fn submit_answer(&self, text: String) {
        if let Some(hub) = self.hub.get().and_then(WeakHub::upgrade) {
            self.idle_at_answer.lock().unwrap().push(hub.idle());
        }
        self.for_main
            .lock()
            .unwrap()
            .push(ForMain::Answer(text.clone()));
        let _ = self.tx.send(text);
    }
}

#[async_trait]
impl SubagentParent for FakeParent {
    fn deps(&self) -> SharedDeps {
        let models = ProviderRef::from(self.provider.clone());
        let d = SharedDeps::new(models, "/p", self.ws.clone())
            .with_ledger(self.ledger.clone())
            .with_clock(self.clock.clone());
        match &*self.adjust.lock().unwrap() {
            Some(adjust) => adjust(d),
            None => d,
        }
    }
    fn base_tools(&self) -> Tools {
        Tools::from_iter([ToolRef::new(GlobTool), ToolRef::new(TaskCreate)])
    }
    async fn system_prompt(
        &self,
        model_spec: &str,
        tools: &[ToolRef],
        files: InstructionFiles,
    ) -> String {
        let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        let files = match files {
            InstructionFiles::Omit => OMITTED,
            _ => "",
        };
        format!(
            "You are haest.\n- Model: {model_spec}\n- Tools: {}{files}",
            names.join(", ")
        )
    }
    fn default_model(&self) -> (String, Option<Effort>) {
        ("fake:main-model".into(), None)
    }
    fn agent_tool_options(&self) -> AgentToolOptions {
        let opts = AgentToolOptions {
            types: self.host.kinds.clone(),
            ..Default::default()
        };
        match self.host.schema_retries {
            Some(n) => opts.with_schema_retries(n),
            None => opts,
        }
    }
    fn sidechains(&self) -> Option<Sidechains> {
        self.host.sidechains.clone()
    }
    fn subagent_tools(&self, subagent_type: Option<&str>) -> Tools {
        match (subagent_type, &self.host.sub_tools) {
            (Some("explore"), _) => Tools::new(),
            (_, Some(tools)) => tools.clone(),
            _ => self.base_tools(),
        }
    }
    fn on_activity(&self, running: &[String]) {
        let gate = self.activity_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            gate.entered.send(running.to_vec()).unwrap();
            let _ = gate.go.recv();
        }
        self.activity.lock().unwrap().push(running.len());
    }
    async fn start_member(
        &self,
        start: &MemberStart,
        _cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<Member, AgentError> {
        match &self.host.lifecycle {
            Some(l) => l.start(start, &self.provider, self).await,
            None => Ok(Member::in_process()),
        }
    }
    fn subagent_note(&self, member: &MemberStart) -> String {
        match self.host.note {
            Some(note) => note(member),
            // What the trait's default says.
            None => subagent_note(member),
        }
    }
    fn on_subagent(&self, id: &str, event: SubagentEvent) {
        if self.host.panic_on_loop && matches!(event, SubagentEvent::Loop(_)) {
            panic!("a host bug while showing a loop event");
        }
        let kind = match event {
            SubagentEvent::Started { .. } => "started",
            SubagentEvent::Loop(LoopEvent::Guard { .. }) => "guard",
            SubagentEvent::Loop(_) => "loop",
            SubagentEvent::InnerCall(_) => "inner",
            SubagentEvent::Stopped { .. } => "stopped",
            SubagentEvent::Message(AgentMessage { from, to, text, .. }) => {
                let id = id.to_string();
                let heard = Heard { id, from, to, text };
                self.heard.lock().unwrap().push(heard);
                "message"
            }
        };
        self.events.lock().unwrap().push((id.to_string(), kind));
    }
}
