//! What the session tests drive: an agent over a scripted model, a tool that
//! waits until it is let go, a model call that waits until it is stopped, and
//! a conversation that records what the driver asked of it.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use futures::{StreamExt as _, stream};
use haest_core::{
    Agent, AgentControl, AgentDeps, AgentOptions, AssistantMessage, Effort, EventSink, InputPart,
    JsonMap, LoopEvent, Message, ModelError, Provider, ProviderEvent, ProviderRequest,
    ResolvedModel, ShutWorkspace, StopReason, Tool, ToolContext, ToolError, ToolOutput, Tools,
    TurnInput, TurnOutcome,
    error::BoxError,
    ledger::Ledger,
    provider::ProviderStream,
    testing::{ScriptedProvider, text_answer},
};
use tokio::sync::Notify;

use crate::{Body, Driven, DrivenStatus, Frame, RewritePrompt, RewritePromptRef, Subscription};

/// A tool that answers once it is let go (or its call is stopped).
pub(super) struct Wait(pub Arc<Notify>);

#[async_trait]
impl Tool for Wait {
    fn name(&self) -> &str {
        "Wait"
    }
    fn description(&self) -> String {
        "Waits until it is let go.".into()
    }
    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "wait"
    }
    async fn execute(&self, _: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        tokio::select! {
            _ = self.0.notified() => Ok(ToolOutput::text("waited")),
            _ = ctx.cancel().cancelled() => Ok(ToolOutput::text("stopped")),
        }
    }
}

/// A model whose first call waits until the turn is stopped (it ends
/// aborted) or, if [`until`](Self::until), it is let go; every later call,
/// and a first call let go, answers from the script.
pub(super) struct Stall {
    calls: AtomicUsize,
    then: ScriptedProvider,
    go: Option<Arc<Notify>>,
}

impl Stall {
    pub(super) fn new(then: ScriptedProvider) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            then,
            go: None,
        })
    }

    /// Its first call goes on to the script once `go` lets it go.
    pub(super) fn until(go: Arc<Notify>, then: ScriptedProvider) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            then,
            go: Some(go),
        })
    }

    pub(super) fn calls(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
    }
}

impl Provider for Stall {
    fn id(&self) -> &str {
        "stall"
    }
    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        if self.calls.fetch_add(1, Ordering::Relaxed) > 0 {
            return self.then.stream(req);
        }
        let (then, go) = (self.then.clone(), self.go.clone());
        let let_go = async move {
            match go {
                Some(go) => go.notified().await,
                None => std::future::pending().await,
            }
        };
        let cancel = req.cancel.clone();
        let model = req.model.clone();
        Box::pin(
            stream::once(async move {
                tokio::select! {
                    () = cancel.cancelled() => {
                        let mut m = AssistantMessage::start("stall", &model);
                        m.stop_reason = StopReason::Aborted;
                        Box::pin(stream::iter([ProviderEvent::Done(m)])) as ProviderStream
                    }
                    () = let_go => then.stream(req),
                }
            })
            .flatten(),
        )
    }
}

fn deps(models: impl Into<haest_core::ModelResolverRef>, tools: Tools) -> AgentDeps {
    AgentDeps::new(
        haest_core::SharedDeps::new(models, "/", ShutWorkspace),
        tools,
        "",
    )
}

/// An agent over `model`, with `tools`.
pub(super) fn agent(model: &ScriptedProvider, tools: Tools) -> Agent {
    Agent::new(
        deps(model.resolver(), tools),
        AgentOptions::new("scripted:m"),
    )
}

/// A bare agent over `model` whose spend goes on `ledger`.
pub(super) fn charged_agent(model: &ScriptedProvider, ledger: &Ledger) -> Agent {
    let shared = haest_core::SharedDeps::new(model.resolver(), "/", ShutWorkspace)
        .with_ledger(ledger.clone());
    Agent::new(
        AgentDeps::new(shared, Tools::new(), ""),
        AgentOptions::new("scripted:m"),
    )
}

/// An agent whose first model call stalls until stopped.
pub(super) fn stalling_agent(stall: &Arc<Stall>) -> Agent {
    let p = stall.clone();
    let resolve = move |spec: &str| -> Result<ResolvedModel, ModelError> {
        let model = spec.split_once(':').map_or(spec, |(_, m)| m).to_string();
        Ok(ResolvedModel::new(p.clone(), model))
    };
    Agent::new(deps(resolve, Tools::new()), AgentOptions::new("stall:m"))
}

/// A text answer per text.
pub(super) fn answers(texts: &[&str]) -> ScriptedProvider {
    ScriptedProvider::new(texts.iter().map(|t| text_answer(t)))
}

/// What the driver asked of a [`Recorded`] conversation.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Asked {
    Human(String),
    /// What the gate was asked about, its parts' texts a blank line apart
    /// ([`logged`]).
    Gate(String),
    /// What a turn ran on, as [`Gate`](Self::Gate) logs it.
    Run(String),
    Wake(String),
    Close,
}

/// `input`'s parts' texts, a blank line apart: what [`Asked`] logs.
fn logged(input: &TurnInput) -> String {
    let texts: Vec<&str> = input.parts().iter().map(InputPart::text).collect();
    texts.join("\n\n")
}

/// A rewriter that puts `[R] ` in front of a person's text.
pub(super) struct Marks;

#[async_trait]
impl RewritePrompt for Marks {
    async fn rewrite_prompt(&self, text: &str) -> String {
        format!("[R] {text}")
    }
}

/// A rewriter that never answers on the text "hang" (a host's prompt
/// expander whose model call stalls); any other text as it is.
pub(super) struct Hangs;

#[async_trait]
impl RewritePrompt for Hangs {
    async fn rewrite_prompt(&self, text: &str) -> String {
        if text == "hang" {
            std::future::pending::<()>().await;
        }
        text.to_string()
    }
}

/// A rewriter with a bug: it panics.
pub(super) struct Panics;

#[async_trait]
impl RewritePrompt for Panics {
    async fn rewrite_prompt(&self, _text: &str) -> String {
        panic!("the rewriter has a bug")
    }
}

/// An agent that records what the driver asks of it, with a gate that lets
/// `gate_passes` turns nobody asked for through and holds the rest.
pub(super) struct Recorded {
    pub agent: Agent,
    pub log: Arc<Mutex<Vec<Asked>>>,
    pub gate_passes: usize,
    pub rewriter: Option<RewritePromptRef>,
    /// Its `close` panics, after it is recorded.
    pub close_panics: bool,
    /// A person's turn first goes on with a turn of its own (on "go on"),
    /// as a durable conversation goes on with a resumed turn, and says it
    /// never read the person's text ([`TurnOutcome::input_unread`]) when
    /// the person stopped that one.
    pub resumes: bool,
    /// So many of its turns end saying they never read their input
    /// ([`TurnOutcome::input_unread`]) though nobody stopped them, as a
    /// durable conversation's does when the turn it goes on with first
    /// fails before it reads the input.
    pub leaves_unread: usize,
    /// What arrived for the conversation (an inbox): it runs as a turn
    /// nobody asked for, or with what the last turn left unread.
    pub arrived: Arc<Mutex<Vec<String>>>,
    /// Input sent while a turn runs joins it ([`Driven::steers_input`]).
    pub steers: bool,
}

impl Recorded {
    pub(super) fn new(agent: Agent, gate_passes: usize) -> Self {
        Self {
            agent,
            log: Arc::default(),
            gate_passes,
            rewriter: None,
            close_panics: false,
            resumes: false,
            leaves_unread: 0,
            arrived: Arc::default(),
            steers: true,
        }
    }

    /// The control's unread steering, then what arrived, as one turn's
    /// input, each its own part.
    fn waiting(&self) -> Option<TurnInput> {
        let mut input = self.agent.control().take_queued().unwrap_or_default();
        input.extend(
            self.arrived
                .lock()
                .unwrap()
                .drain(..)
                .map(InputPart::Message),
        );
        (!input.is_empty()).then_some(input)
    }

    /// One of [`leaves_unread`](Self::leaves_unread)'s turns, when one is
    /// left: it goes on with "go on" and ends saying its input is unread.
    async fn left_unread(&mut self, sink: &mut dyn EventSink) -> Option<TurnOutcome> {
        if self.leaves_unread == 0 {
            return None;
        }
        self.leaves_unread -= 1;
        let mut end = self.agent.run("go on", sink).await;
        end.input_unread = true;
        Some(end)
    }

    fn note(&self, asked: Asked) {
        self.log.lock().unwrap().push(asked);
    }
}

#[async_trait]
impl Driven for Recorded {
    fn control(&self) -> AgentControl {
        self.agent.control()
    }
    async fn run(&mut self, input: TurnInput, sink: &mut dyn EventSink) -> TurnOutcome {
        self.note(Asked::Run(logged(&input)));
        if let Some(end) = self.left_unread(sink).await {
            return end;
        }
        self.agent.run(input, sink).await
    }
    fn rewriter(&self) -> Option<RewritePromptRef> {
        self.rewriter.clone()
    }
    fn steers_input(&self) -> bool {
        self.steers
    }
    async fn human_turn(&mut self, text: &str, sink: &mut dyn EventSink) -> TurnOutcome {
        self.note(Asked::Human(text.to_string()));
        if let Some(end) = self.left_unread(sink).await {
            return end;
        }
        if self.resumes {
            let mut resumed = self.agent.run("go on", sink).await;
            if self.agent.control().interrupted() {
                resumed.input_unread = true;
                return resumed;
            }
        }
        self.run(text.into(), sink).await
    }
    fn next_agent_turn(&mut self) -> Option<TurnInput> {
        let input = self.waiting()?;
        self.gate_agent(input)
    }
    fn take_unread(&mut self) -> Option<TurnInput> {
        self.waiting()
    }
    fn gate_agent(&mut self, input: TurnInput) -> Option<TurnInput> {
        self.note(Asked::Gate(logged(&input)));
        let passed = (self.log.lock().unwrap().iter())
            .filter(|a| matches!(a, Asked::Gate(_)))
            .count();
        (passed <= self.gate_passes).then_some(input)
    }
    fn history(&self) -> Vec<Message> {
        self.agent.history().to_vec()
    }
    fn status(&self) -> DrivenStatus {
        Driven::status(&self.agent)
    }
    fn set_model_spec(&mut self, spec: &str) -> Result<(), BoxError> {
        Driven::set_model_spec(&mut self.agent, spec)
    }
    fn set_effort(&mut self, effort: Option<Effort>) {
        self.agent.set_effort(effort);
    }
    async fn clear(&mut self) -> Result<(), BoxError> {
        self.agent.replace_history(Vec::new());
        Ok(())
    }
    async fn wake(&mut self, event: &str, _payload: serde_json::Value) -> Result<(), BoxError> {
        self.note(Asked::Wake(event.to_string()));
        Ok(())
    }
    async fn close(&mut self) {
        self.note(Asked::Close);
        assert!(!self.close_panics, "close has a bug");
    }
}

/// An agent whose `arrival` is written by hand, as `#[async_trait]` spells
/// it, so it counts each call (not each poll) and never resolves: work a
/// host does in the call itself, outside the future, shows.
pub(super) struct CountsArrival {
    pub agent: Agent,
    pub calls: Arc<AtomicUsize>,
}

#[async_trait]
impl Driven for CountsArrival {
    fn control(&self) -> AgentControl {
        self.agent.control()
    }
    async fn run(&mut self, input: TurnInput, sink: &mut dyn EventSink) -> TurnOutcome {
        self.agent.run(input, sink).await
    }
    fn arrival<'l0, 'at>(&'l0 mut self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send + 'at>>
    where
        'l0: 'at,
        Self: 'at,
    {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::pending())
    }
    fn history(&self) -> Vec<Message> {
        self.agent.history().to_vec()
    }
    fn status(&self) -> DrivenStatus {
        Driven::status(&self.agent)
    }
    fn set_model_spec(&mut self, spec: &str) -> Result<(), BoxError> {
        Driven::set_model_spec(&mut self.agent, spec)
    }
    fn set_effort(&mut self, effort: Option<Effort>) {
        self.agent.set_effort(effort);
    }
    async fn clear(&mut self) -> Result<(), BoxError> {
        Ok(())
    }
}

/// An agent whose `close` says it was called: the driver ends right after.
pub(super) struct MarksItsClose {
    pub agent: Agent,
    pub closing: Arc<AtomicBool>,
}

#[async_trait]
impl Driven for MarksItsClose {
    fn control(&self) -> AgentControl {
        self.agent.control()
    }
    async fn run(&mut self, input: TurnInput, sink: &mut dyn EventSink) -> TurnOutcome {
        self.agent.run(input, sink).await
    }
    fn history(&self) -> Vec<Message> {
        self.agent.history().to_vec()
    }
    fn status(&self) -> DrivenStatus {
        Driven::status(&self.agent)
    }
    fn set_model_spec(&mut self, spec: &str) -> Result<(), BoxError> {
        Driven::set_model_spec(&mut self.agent, spec)
    }
    fn set_effort(&mut self, effort: Option<Effort>) {
        self.agent.set_effort(effort);
    }
    async fn clear(&mut self) -> Result<(), BoxError> {
        Ok(())
    }
    async fn close(&mut self) {
        self.closing.store(true, Ordering::Release);
    }
}

/// Frames until (and with) the first that `stop` picks; panics after 5 s.
pub(super) async fn until(
    sub: &mut Subscription,
    stop: impl Fn(&Frame) -> bool,
) -> Vec<Arc<Frame>> {
    let mut seen = Vec::new();
    let read = async {
        while let Some(frame) = sub.recv().await {
            let done = stop(&frame);
            seen.push(frame);
            if done {
                return;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), read)
        .await
        .expect("the frame never came");
    seen
}

/// Whether a frame is the conversation's own turn end.
pub(super) fn turn_end(frame: &Frame) -> bool {
    frame.path.is_main() && matches!(frame.body, Body::Loop(LoopEvent::TurnEnd { .. }))
}

/// What `fut` gives; panics, naming the caller's line, when it has not
/// answered within 5 s.
#[track_caller]
pub(super) fn within<F: IntoFuture>(fut: F) -> impl Future<Output = F::Output> {
    let at = std::panic::Location::caller();
    async move {
        tokio::time::timeout(Duration::from_secs(5), fut)
            .await
            .unwrap_or_else(|_| panic!("no answer within 5 s at {at}"))
    }
}

/// Asks until `session`'s snapshot says a turn runs: a request sent with
/// the input reaches the driver before it claims the turn (requests are
/// read in the order sent), so the first answer may still be idle.
pub(super) async fn started<D: Driven>(session: &crate::SessionHandle<D>) {
    let running = async {
        while !matches!(session.snapshot().await, Ok(s) if s.state == haest_wire::State::Running) {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("the turn never started");
}

/// Polls until `cond` holds; panics after 5 s.
pub(super) async fn eventually(cond: impl Fn() -> bool) {
    let wait = async {
        while !cond() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), wait)
        .await
        .expect("it never happened");
}
