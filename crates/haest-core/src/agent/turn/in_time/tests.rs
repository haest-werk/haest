//! A step that runs across the turn's time cap is cut there: on paused
//! time, with the host's clock following it. A hook across the cap
//! (hooks.rs), a turn stopped inside the grace (stops.rs), a durable resume
//! (resume.rs), a stop between the reads of a step's end (pairing.rs).

mod hooks;
mod pairing;
mod resume;
mod stops;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use futures::stream;
use serde_json::json;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{CUT, CUT_GRACE};
use crate::{
    Agent, AgentDeps, AgentHooks, AgentOptions, ResolvedModel, SharedDeps, Tools,
    agent::test_support::{FnTool, MemWorkspace, turn_caps},
    caps::ConversationCaps,
    error::BoxError,
    events::TurnOutcome,
    ledger::{Ledger, NoLedgerHooks},
    messages::{AssistantMessage, Message, StopReason, ToolResultMessage, Usage},
    provider::{ModelError, Provider, ProviderEvent, ProviderRef, ProviderRequest, ProviderStream},
    remedy::Limit,
    run::{MemoryRunStore, RunKey, Served},
    session::repair::check_pairs,
    testing::{ScriptedProvider, tool_answer},
    tool::{ToolOutput, ToolRef},
};

const CAP: Duration = Duration::from_secs(60);

/// An agent on `provider` with `tools`, a 60 s time cap and a clock that
/// follows tokio's (paused) time, charging `ledger`.
fn agent(provider: impl Into<ProviderRef>, tools: Vec<ToolRef>, ledger: &Ledger) -> Agent {
    agent_on(provider, tools, ledger, AgentOptions::new("fake:m1"))
}

/// [`agent`], with `options`.
fn agent_on(
    provider: impl Into<ProviderRef>,
    tools: Vec<ToolRef>,
    ledger: &Ledger,
    options: AgentOptions,
) -> Agent {
    let provider = provider.into();
    let resolve = move |_: &str| Ok::<_, ModelError>(ResolvedModel::new(provider.clone(), "m"));
    let start = Instant::now();
    let clock = move || 1_000_000 + u64::try_from(start.elapsed().as_millis()).unwrap();
    let shared = SharedDeps::new(resolve, "/tmp", MemWorkspace::default())
        .with_ledger(ledger.clone())
        .with_clock(clock)
        .with_turn_caps(turn_caps(|c| c.max_turn_time = CAP));
    Agent::new(AgentDeps::new(shared, Tools::from(tools), "sys"), options)
}

fn ledger() -> Ledger {
    Ledger::new(ConversationCaps::default(), NoLedgerHooks)
}

/// The result of call `id` in `agent`'s history.
fn result(agent: &Agent, id: &str) -> ToolResultMessage {
    (agent.history().iter())
        .find_map(|m| match m {
            Message::Tool(r) if r.tool_call_id == id => Some(r.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no result for {id}"))
}

fn capped_on_time(end: &TurnOutcome) -> bool {
    end.stop_reason == StopReason::MaxTokens && end.limit == Some(Limit::TurnTime(CAP))
}

/// A model whose stream runs until its request is cancelled, then ends
/// [`StopReason::Aborted`] with what it had billed, as a real provider does.
struct Slow;

impl Provider for Slow {
    fn id(&self) -> &str {
        "slow"
    }
    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        let cut = async move {
            req.cancel.cancelled().await;
            let mut msg = AssistantMessage::start("slow", "m");
            msg.stop_reason = StopReason::Aborted;
            msg.usage = Usage::default().with_cost_usd(0.5);
            ProviderEvent::Done(msg)
        };
        Box::pin(stream::once(cut))
    }
}

#[tokio::test(start_paused = true)]
async fn a_model_call_running_across_the_time_cap_is_cut_there_and_its_spend_is_booked() {
    let ledger = ledger();
    let mut agent = agent(Slow, Vec::new(), &ledger);
    let start = Instant::now();
    let end = agent.run("go", &mut Vec::new()).await;
    assert_eq!(start.elapsed(), CAP);
    assert!(capped_on_time(&end), "{end:?}");
    assert_eq!(ledger.usd(), 0.5, "the cut call is booked");
    check_pairs(agent.history().to_vec()).unwrap();
}

/// A tool that stops where it is when its call is cancelled, noting
/// whether the stop was final by then.
fn stops_on_cancel(final_stop: &Arc<AtomicBool>) -> ToolRef {
    let seen = final_stop.clone();
    FnTool::arc("Wait", false, move |_, ctx| {
        let seen = seen.clone();
        async move {
            ctx.cancel().cancelled().await;
            let fin = ctx.final_stop().is_some_and(|s| s.is_cancelled());
            seen.store(fin, Ordering::SeqCst);
            Ok(ToolOutput::text("stopped where it was"))
        }
    })
}

/// Echo, counting its runs.
fn counted(runs: &Arc<AtomicUsize>) -> ToolRef {
    let runs = runs.clone();
    FnTool::arc("Echo", false, move |_, _| {
        runs.fetch_add(1, Ordering::SeqCst);
        async { Ok(ToolOutput::text("echo")) }
    })
}

#[tokio::test(start_paused = true)]
async fn a_tool_running_across_the_cap_lands_its_own_result_and_the_next_call_never_starts() {
    let (final_stop, echoes) = (Arc::default(), Arc::default());
    let p = ScriptedProvider::new([tool_answer(&[
        ("c1", "Wait", json!({})),
        ("c2", "Echo", json!({})),
    ])]);
    let tools = vec![stops_on_cancel(&final_stop), counted(&echoes)];
    let mut agent = agent(p.clone(), tools, &ledger());
    let start = Instant::now();
    let end = agent.run("go", &mut Vec::new()).await;
    assert_eq!(start.elapsed(), CAP);
    assert!(capped_on_time(&end), "{end:?}");
    assert_eq!(result(&agent, "c1").content, "stopped where it was");
    assert!(final_stop.load(Ordering::SeqCst), "its stop was final");
    let c2 = result(&agent, "c2");
    assert_eq!((c2.content.as_str(), c2.is_error), (CUT, true));
    assert_eq!(echoes.load(Ordering::SeqCst), 0, "c2 never ran");
    assert_eq!(p.requests().len(), 1);
    check_pairs(agent.history().to_vec()).unwrap();
}

/// A tool that never returns and ignores its cancel.
fn hangs() -> ToolRef {
    FnTool::arc("Hang", false, |_, _| std::future::pending())
}

/// The loop hook a [`WaitsAt`] host is slow in.
#[derive(Debug, Clone, Copy, PartialEq)]
enum At {
    BeforeModelCall,
    AfterModelCall,
    BeforeTurnEnd,
}

/// A host whose hook runs until its cancel fires, as a slow one that heeds
/// it (a summary on a slow model) does, then answers as the default would.
struct WaitsAt(At);

impl WaitsAt {
    async fn wait(&self, at: At, cancel: &CancellationToken) {
        if self.0 == at {
            cancel.cancelled().await;
        }
    }
}

#[async_trait]
impl AgentHooks for WaitsAt {
    async fn before_model_call(
        &self,
        _: &mut Agent,
        c: &CancellationToken,
    ) -> Result<(), BoxError> {
        self.wait(At::BeforeModelCall, c).await;
        Ok(())
    }
    async fn after_model_call(
        &self,
        _: &mut Agent,
        _: &AssistantMessage,
        c: &CancellationToken,
    ) -> Result<(), BoxError> {
        self.wait(At::AfterModelCall, c).await;
        Ok(())
    }
    async fn before_turn_end(
        &self,
        _: &mut Agent,
        _: &TurnOutcome,
        c: &CancellationToken,
    ) -> Result<Option<String>, BoxError> {
        self.wait(At::BeforeTurnEnd, c).await;
        Ok(None)
    }
}

#[tokio::test(start_paused = true)]
async fn a_tool_that_ignores_its_cancel_is_given_up_on_after_the_grace_and_answered_cut() {
    let p = ScriptedProvider::new([tool_answer(&[("c1", "Hang", json!({}))])]);
    let mut agent = agent(p, vec![hangs()], &ledger());
    let start = Instant::now();
    let end = agent.run("go", &mut Vec::new()).await;
    assert_eq!(start.elapsed(), CAP + CUT_GRACE);
    assert!(capped_on_time(&end), "{end:?}");
    let c1 = result(&agent, "c1");
    assert_eq!((c1.content.as_str(), c1.is_error), (CUT, true));
    check_pairs(agent.history().to_vec()).unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_durable_run_cut_at_its_time_cap_ends_recorded_like_any_capped_run() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let p = ScriptedProvider::new([tool_answer(&[("c1", "Hang", json!({}))])]);
    let mut agent = agent(p, vec![hangs()], &ledger());
    agent.map_deps(|d| d.with_run_store(store.clone()));
    let ran = agent.run_durable(&key, "go", &mut Vec::new()).await;
    assert_eq!(ran.unwrap().limit, Some(Limit::TurnTime(CAP)));
    // Asked again, the run is over: its end is served from the store.
    let again = agent.run_durable(&key, "go", &mut Vec::new()).await;
    let again = again.unwrap();
    assert_eq!(
        (again.limit, again.served),
        (Some(Limit::TurnTime(CAP)), Served::Stored)
    );
}
