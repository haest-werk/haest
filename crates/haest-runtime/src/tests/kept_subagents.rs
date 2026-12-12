//! T46 in the runtime: a subagent kept after it ended to be resumed
//! (`subagent_resumes`) belongs to the conversation that started it, so the
//! human's /clear lets it go.

use std::sync::Arc;

use crate::Resume;
use futures::stream;
use haest_core::{
    Message, Provider, ProviderEvent, ProviderRequest, ProviderStream, ResolvedModel,
    caps::SubagentCaps,
    fs::MemFs,
    provider::ModelError,
    testing::{text_answer, tool_answer},
};
use haest_settings::{BuiltinTools, Settings};
use haest_tools::{AgentDirectory, AgentError, AgentMessage, MAIN_AGENT, Sender};
use serde_json::json;

use crate::{
    BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// Main starts the scout in the foreground, then answers "ok"; the scout
/// calls a tool every model call, so its one-call cap stops it.
#[derive(Clone)]
struct Model;

impl Provider for Model {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        let calls = (req.messages.iter())
            .filter(|m| matches!(m, Message::Assistant(_)))
            .count();
        let answer = if req.system.contains("# You are a subagent") {
            tool_answer(&[("g", "Glob", json!({"pattern": "*"}))])
        } else if calls == 0 {
            let spawn = json!({"description": "scout", "name": "scout", "prompt": "look"});
            tool_answer(&[("c1", "Agent", spawn)])
        } else {
            text_answer("ok")
        };
        Box::pin(stream::once(async move { ProviderEvent::Done(answer) }))
    }
}

async fn built() -> Runtime<Recorded> {
    built_over(Arc::new(MemFs::new()), BuildOptions::default()).await
}

/// The runtime over `fs`, as `opts` build it (a resume of an earlier one).
async fn built_over(fs: Arc<MemFs>, opts: BuildOptions) -> Runtime<Recorded> {
    let settings = Settings {
        agents: true,
        subagents: SubagentCaps {
            steps: 1,
            resumes: 1,
            ..SubagentCaps::default()
        },
        approvals: false,
        tools: BuiltinTools::NONE,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    };
    let resolve = move |_: &str| Ok::<_, ModelError>(ResolvedModel::new(Model, "m"));
    let inputs = RuntimeInputs::new(settings, World::files(fs))
        .with_providers(crate::testkit::unnudged())
        .with_models(resolve);
    build(inputs, Recorded::default(), Deny, opts)
        .await
        .unwrap()
}

/// A scout kept after its cap (its result says it can be resumed) is let
/// go by /clear: a message from main to it is refused as finished, since
/// the fresh conversation keeps none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clear_lets_go_of_the_subagents_kept_to_be_resumed() {
    let mut rt = built().await;
    let end = rt.human_turn("go", &mut |_| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    let resumable = (rt.agent().history().iter())
        .any(|m| matches!(m, Message::Tool(t) if t.content.contains("can be resumed")));
    assert!(resumable, "{:?}", rt.agent().history());
    rt.clear().await.unwrap();
    let message = AgentMessage::new(Sender::Agent(MAIN_AGENT.into()), "scout", "go on");
    let finished = AgentError::Finished {
        name: "scout".into(),
        running: vec![MAIN_AGENT.to_string()],
    };
    assert_eq!(rt.subagents().deliver(message), Err(finished));
    rt.shut_down().await;
}

/// A scout kept after its cap is kept on disk beside the session: the
/// session resumed in another process (a restart) can still be told to go on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resumed_session_can_resume_the_subagents_that_ended_before() {
    let fs = Arc::new(MemFs::new());
    let mut rt = built_over(fs.clone(), BuildOptions::default()).await;
    let end = rt.human_turn("go", &mut |_| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    let id = rt.session_id();
    rt.shut_down().await;
    drop(rt);

    let opts = BuildOptions {
        resume: Resume::Id(id),
        ..BuildOptions::default()
    };
    let back = built_over(fs, opts).await;
    let message = AgentMessage::new(Sender::Agent(MAIN_AGENT.into()), "scout", "go on");
    // Nobody knows how long it idled before the restart: its cache is
    // taken as cold, so main must say it wakes it (T148).
    let cold = back.subagents().deliver(message.clone());
    assert!(
        matches!(cold, Err(AgentError::NeedsWakeUp { idle: None, .. })),
        "{cold:?}"
    );
    let said = back.subagents().deliver(message.with_wake_up(true));
    assert!(said.is_ok(), "{said:?}");
    back.shut_down().await;
}
