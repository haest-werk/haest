//! T37's edges in the runtime: a background subagent's answer that lands as
//! main's turn ends, or as the conversation goes idle, reaches main exactly
//! once: steered into the turn, left unread by it, or a turn of its own.

use std::{sync::Arc, time::Duration};

use futures::stream;
use haest_core::{
    LoopEvent, Message, Provider, ProviderEvent, ProviderRequest, ProviderStream, ResolvedModel,
    caps::SubagentCaps,
    fs::MemFs,
    provider::ModelError,
    testing::{text_answer, tool_answer},
};
use haest_settings::{BuiltinTools, Settings};
use serde_json::json;
use tokio::sync::Notify;

use crate::{
    BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

const HEADER: &str = "[Agent \"scout\" finished]";

/// Main starts the scout in the background, then answers "ok" after setting
/// the scout free and yielding `yields` times: the scout's answer races the
/// end of main's turn. Main's later calls answer "noted".
#[derive(Clone)]
struct Race {
    free: Arc<Notify>,
    yields: u64,
}

impl Provider for Race {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        let free = self.free.clone();
        if req.system.contains("# You are a subagent") {
            return Box::pin(stream::once(async move {
                free.notified().await;
                ProviderEvent::Done(text_answer("found it"))
            }));
        }
        let calls = (req.messages.iter())
            .filter(|m| matches!(m, Message::Assistant(_)))
            .count();
        let yields = self.yields;
        Box::pin(stream::once(async move {
            let answer = match calls {
                0 => {
                    let spawn = json!({"description": "scout", "name": "scout", "prompt": "look", "run_in_background": true});
                    tool_answer(&[("c1", "Agent", spawn)])
                }
                1 => {
                    free.notify_one();
                    for _ in 0..yields {
                        tokio::task::yield_now().await;
                    }
                    text_answer("ok")
                }
                _ => text_answer("noted"),
            };
            ProviderEvent::Done(answer)
        }))
    }
}

async fn built(model: &Race) -> Runtime<Recorded> {
    let settings = Settings {
        agents: true,
        subagents: SubagentCaps::default(),
        approvals: false,
        tools: BuiltinTools::NONE,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    };
    let model = model.clone();
    let resolve = move |_: &str| Ok::<_, ModelError>(ResolvedModel::new(model.clone(), "m"));
    let inputs =
        RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new()))).with_models(resolve);
    build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap()
}

/// How often main's history holds the scout's answer.
fn in_history(rt: &Runtime<Recorded>) -> usize {
    (rt.agent().history().iter())
        .filter(|m| matches!(m, Message::User(u) if u.content.contains(HEADER)))
        .count()
}

/// Thirty runs, main's last answer later each time: the answer is steered
/// into main's turn (it then reads it), left unread as the turn ends (the
/// next agent turn takes it from the turn's queue), or arrives once main is
/// idle (the next agent turn takes it from the inbox). Every path came up
/// when it was written (10, 13 and 7 runs). Never none, never two.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_background_answer_racing_the_end_of_mains_turn_reaches_main_once() {
    for run in 0..30 {
        // From none to past the scout's answer: each lands at another point
        // of main's last step.
        let model = Race {
            free: Arc::new(Notify::new()),
            yields: run * 4,
        };
        let mut rt = built(&model).await;
        let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
        assert_eq!(end.error, None, "run {run}: {end:?}");
        let steered = in_history(&rt);
        let mut taken = 0;
        if steered == 0 {
            let mut next = rt.next_agent_turn();
            if next.is_none() {
                let wait = tokio::time::timeout(Duration::from_secs(10), rt.inbox_mut().wait());
                assert_eq!(wait.await, Ok(true), "run {run}: the answer arrives");
                next = rt.next_agent_turn();
            }
            let next = next.unwrap_or_default();
            taken = next.matches(HEADER).count();
            let end = rt.run(&next, &mut |_: LoopEvent| {}).await;
            assert_eq!(end.error, None, "run {run}: {end:?}");
        }
        assert_eq!(
            steered + taken,
            1,
            "run {run}: steered {steered}, taken {taken}"
        );
        assert!(rt.subagents().idle(), "run {run}");
        assert_eq!(rt.next_agent_turn(), None, "run {run}: nothing more");
        assert_eq!(in_history(&rt), 1, "run {run}");
        rt.shut_down().await;
    }
}
