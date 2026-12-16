//! T37's edges in the runtime: a background subagent's answer that lands as
//! main's turn ends, or as the conversation goes idle, reaches main exactly
//! once: steered into the turn, left unread by it, or a turn of its own.
//! A host mod sets the scout free at the point each path needs and holds
//! main there until the answer is queued for it: each path is hit on
//! purpose (RS-TEST-3).

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use futures::stream;
use haest_core::{
    Agent, AssistantMessage, BoxError, LoopEvent, Message, Provider, ProviderEvent,
    ProviderRequest, ProviderStream, ResolvedModel, TurnOutcome,
    caps::SubagentCaps,
    fs::MemFs,
    provider::ModelError,
    testing::{task_notifications, text_answer, tool_answer},
};
use haest_mods::{Mod, ModEnv, Step, TurnEnd};
use haest_settings::{BuiltinTools, Settings};
use serde_json::json;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::{
    BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// How many of the scout's answers `text` holds, each Claude Code's block
/// for it (T172).
fn scout_answers(text: &str) -> usize {
    (task_notifications(text).iter())
        .filter(|n| n.task_id == "scout" && n.status.as_deref() == Some("completed"))
        .count()
}

/// Main's answer that would end its turn.
const LAST: &str = "ok";

/// Main starts the scout in the background, then answers [`LAST`]; its
/// later calls answer "noted". The scout answers once `free` lets it.
#[derive(Clone)]
struct Model {
    free: Arc<Notify>,
}

impl Provider for Model {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        if req.system.contains("# You are a subagent") {
            let free = self.free.clone();
            return Box::pin(stream::once(async move {
                free.notified().await;
                ProviderEvent::Done(text_answer("found it"))
            }));
        }
        let calls = (req.messages.iter())
            .filter(|m| matches!(m, Message::Assistant(_)))
            .count();
        let answer = match calls {
            0 => {
                let spawn = json!({"description": "scout", "name": "scout", "prompt": "look", "run_in_background": true});
                tool_answer(&[("c1", "Agent", spawn)])
            }
            1 => text_answer(LAST),
            _ => text_answer("noted"),
        };
        Box::pin(stream::once(async move { ProviderEvent::Done(answer) }))
    }
}

/// Where the scout's answer reaches main.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Path {
    /// Set free once main's last answer lands: the answer is steered into
    /// the turn before its last look at the queue, and the turn reads it.
    Steered,
    /// Set free as the turn ends, after that look: the answer waits unread
    /// in the turn's queue, and the next agent turn takes it there.
    Unread,
    /// Set free once main is idle: the answer reaches the inbox.
    Idle,
}

/// A host mod that sets the scout free on main's [`LAST`] answer, at
/// `model.after` or at `turn.end`, and holds main there until the scout's
/// answer is queued for it.
struct Frees {
    free: Arc<Notify>,
    path: Path,
}

impl Frees {
    /// An error when the answer is not queued within 10 s, so the test
    /// fails on what main got instead of hanging.
    async fn free_until_queued(&self, agent: &Agent) -> Result<(), BoxError> {
        self.free.notify_one();
        let control = agent.control();
        let queued = async {
            loop {
                // Nothing peeks at the queue: taken, then put back as it was.
                if let Some(queued) = control.take_queued() {
                    for part in queued {
                        control.steer(part);
                    }
                    return;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        let queued = tokio::time::timeout(Duration::from_secs(10), queued).await;
        queued.map_err(|elapsed| format!("the scout's answer was never queued: {elapsed}").into())
    }
}

fn says_last(agent: &Agent) -> bool {
    matches!(agent.history().last(), Some(Message::Assistant(a)) if a.text() == LAST)
}

#[async_trait]
impl Mod for Frees {
    fn name(&self) -> &str {
        "frees"
    }
    async fn model_after(
        &self,
        agent: &mut Agent,
        _: &AssistantMessage,
        _: &CancellationToken,
        _: &ModEnv,
    ) -> Result<Step, BoxError> {
        if self.path == Path::Steered && says_last(agent) {
            self.free_until_queued(agent).await?;
        }
        Ok(Step::Pass)
    }
    async fn turn_end(
        &self,
        agent: &mut Agent,
        _: &TurnOutcome,
        _: &CancellationToken,
        _: &ModEnv,
    ) -> Result<TurnEnd, BoxError> {
        if self.path == Path::Unread && says_last(agent) {
            self.free_until_queued(agent).await?;
        }
        Ok(TurnEnd::Pass)
    }
}

async fn built(path: Path, free: &Arc<Notify>) -> Runtime<Recorded> {
    let settings = Settings {
        agents: true,
        subagents: SubagentCaps::default(),
        approvals: false,
        tools: BuiltinTools::NONE,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    };
    let model = Model { free: free.clone() };
    let resolve = move |_: &str| Ok::<_, ModelError>(ResolvedModel::new(model.clone(), "m"));
    let frees = Frees {
        free: free.clone(),
        path,
    };
    let inputs = RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
        .with_models(resolve)
        .with_mod(frees);
    build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap()
}

/// How often main's history holds the scout's answer.
fn in_history(rt: &Runtime<Recorded>) -> usize {
    (rt.agent().history().iter())
        .filter(|m| matches!(m, Message::User(u) if scout_answers(&u.content) > 0))
        .count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_background_answer_racing_the_end_of_mains_turn_reaches_main_once() {
    for path in [Path::Steered, Path::Unread, Path::Idle] {
        let free = Arc::new(Notify::new());
        let mut rt = built(path, &free).await;
        let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
        assert_eq!(end.error, None, "{path:?}: {end:?}");
        let steered = in_history(&rt);
        assert_eq!(steered, usize::from(path == Path::Steered), "{path:?}");
        if path == Path::Idle {
            assert_eq!(rt.next_agent_turn(), None, "nothing came during the turn");
            free.notify_one();
            let wait = tokio::time::timeout(Duration::from_secs(10), rt.inbox_mut().wait());
            assert_eq!(wait.await, Ok(true), "the answer arrives");
        }
        let next = rt.next_agent_turn();
        if path == Path::Steered {
            assert_eq!(next, None, "the turn read it");
        } else {
            let next = next.unwrap_or_default();
            let answers = next.parts().iter().map(|p| scout_answers(p.text()));
            assert_eq!(answers.sum::<usize>(), 1, "{path:?}: {next:?}");
            let end = rt.run(next.clone(), &mut |_: LoopEvent| {}).await;
            assert_eq!(end.error, None, "{path:?}: {end:?}");
        }
        assert!(rt.subagents().idle(), "{path:?}");
        assert_eq!(rt.next_agent_turn(), None, "{path:?}: nothing more");
        assert_eq!(in_history(&rt), 1, "{path:?}");
        rt.shut_down().await;
    }
}

/// T135: a background subagent still running can wake main (its answer is
/// due, and even print mode waits for it): a text reply then is no real
/// end, and gets no quiet nudge. Once its answer was handed back, nothing
/// can.
#[tokio::test(flavor = "multi_thread")]
async fn a_background_subagent_running_can_wake_main() {
    let free = Arc::new(Notify::new());
    let mut rt = built(Path::Idle, &free).await;
    let hooks = rt.agent().deps().shared().hooks().clone();
    let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    assert!(hooks.can_wake(), "the scout still runs");

    free.notify_one();
    let wait = tokio::time::timeout(Duration::from_secs(10), rt.inbox_mut().wait());
    assert_eq!(wait.await, Ok(true), "the answer arrives");
    let next = rt.next_agent_turn().unwrap_or_default();
    let end = rt.run(next.clone(), &mut |_: LoopEvent| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    assert!(!hooks.can_wake(), "nothing is out");
    rt.shut_down().await;
}
