//! T152: a subagent's requests follow the `[cache]` setting as main's do:
//! its TTLs, and the per-model override of the model it runs on. A
//! subagent restored after a restart and resumed (T144, T148) too.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::stream;
use haest_core::{
    Message, ModelError, Provider, ProviderEvent, ProviderRequest, ProviderStream, ResolvedModel,
    cache::{CachePlan, CacheTtl},
    caps::SubagentCaps,
    fs::MemFs,
    testing::{text_answer, tool_answer},
};
use haest_settings::{BreakpointTtl, BuiltinTools, CacheOverride, CacheSettings, Settings};
use haest_tools::{AgentDirectory, AgentMessage, MAIN_AGENT, Sender};
use serde_json::json;
use tokio::sync::Notify;

use crate::{
    BuildOptions, Resume, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// What main sends the scout to resume it.
const MSG: &str = "go on";

/// One model call: whether a subagent made it, whether it was the scout's
/// resumed turn, and the cache plan it went out with.
#[derive(Debug, Clone)]
struct Call {
    subagent: bool,
    resumed: bool,
    cache: CachePlan,
}

/// Main starts the scout in the foreground, then answers "ok"; the scout
/// answers "done". `resumed` is told when the scout's resumed turn calls.
#[derive(Clone, Default)]
struct Model {
    calls: Arc<Mutex<Vec<Call>>>,
    resumed: Arc<Notify>,
}

impl Provider for Model {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        let subagent = req.system.contains("# You are a subagent");
        let resumed = subagent
            && (req.messages.iter())
                .any(|m| matches!(m, Message::User(u) if u.content.contains(MSG)));
        let calls = (req.messages.iter())
            .filter(|m| matches!(m, Message::Assistant(_)))
            .count();
        let answer = if subagent {
            text_answer("done")
        } else if calls == 0 {
            let spawn = json!({"description": "scout", "name": "scout", "prompt": "look"});
            tool_answer(&[("c1", "Agent", spawn)])
        } else {
            text_answer("ok")
        };
        let call = Call {
            subagent,
            resumed,
            cache: req.cache,
        };
        self.calls.lock().unwrap().push(call);
        if resumed {
            self.resumed.notify_one();
        }
        Box::pin(stream::once(async move { ProviderEvent::Done(answer) }))
    }
}

/// `[cache]` with the history kept an hour (so the breakpoints before it,
/// the system prompt's, are raised to an hour too), and no system prompt
/// breakpoint on the subagents' model alone.
fn cache() -> CacheSettings {
    let sub = CacheOverride {
        system: Some(BreakpointTtl::Off),
        ..CacheOverride::default()
    };
    CacheSettings {
        history: BreakpointTtl::OneHour,
        models: BTreeMap::from([("scripted:sub".to_string(), sub)]),
        ..CacheSettings::default()
    }
}

/// The runtime over `fs` as `opts` build it: main on `scripted:main`, its
/// subagents on `scripted:sub`, an ended one kept to be resumed.
async fn built(fs: Arc<MemFs>, opts: BuildOptions, model: &Model) -> Runtime<Recorded> {
    let settings = Settings {
        model_spec: "scripted:main".into(),
        subagent_model_spec: Some("scripted:sub".into()),
        agents: true,
        subagents: SubagentCaps {
            resumes: 1,
            ..SubagentCaps::default()
        },
        cache: cache(),
        approvals: false,
        tools: BuiltinTools::NONE,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    };
    let model = model.clone();
    let resolve = move |spec: &str| match spec.strip_prefix("scripted:") {
        Some(id) => Ok(ResolvedModel::new(model.clone(), id)),
        None => Err(ModelError::BadSpec { spec: spec.into() }),
    };
    let inputs = RuntimeInputs::new(settings, World::files(fs))
        .with_providers(crate::testkit::unnudged())
        .with_models(resolve);
    build(inputs, Recorded::default(), Deny, opts)
        .await
        .unwrap()
}

/// The (system, history) TTLs of the calls `pick` keeps.
fn ttls(model: &Model, pick: impl Fn(&Call) -> bool) -> Vec<(Option<CacheTtl>, Option<CacheTtl>)> {
    let calls = model.calls.lock().unwrap();
    (calls.iter().filter(|c| pick(c)))
        .map(|c| (c.cache.system, c.cache.history))
        .collect()
}

const HOUR: Option<CacheTtl> = Some(CacheTtl::OneHour);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subagents_requests_follow_the_cache_setting_and_its_models_override() {
    let model = Model::default();
    let mut rt = built(Arc::new(MemFs::new()), BuildOptions::default(), &model).await;
    let end = rt.human_turn("go", &mut |_| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    let main = ttls(&model, |c| !c.subagent);
    let sub = ttls(&model, |c| c.subagent);
    assert!(!main.is_empty() && !sub.is_empty(), "{main:?} {sub:?}");
    assert!(main.iter().all(|t| *t == (HOUR, HOUR)), "main: {main:?}");
    assert!(sub.iter().all(|t| *t == (None, HOUR)), "subagent: {sub:?}");
    rt.shut_down().await;
}

/// The scout ended in an earlier process, kept on disk: resumed in a new
/// one, its requests follow the setting too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restored_and_resumed_subagent_follows_the_cache_setting() {
    let fs = Arc::new(MemFs::new());
    let first = Model::default();
    let mut rt = built(fs.clone(), BuildOptions::default(), &first).await;
    let end = rt.human_turn("go", &mut |_| {}).await;
    assert_eq!(end.error, None, "{end:?}");
    let id = rt.session_id();
    rt.shut_down().await;
    drop(rt);

    let model = Model::default();
    let opts = BuildOptions {
        resume: Resume::Id(id),
        ..BuildOptions::default()
    };
    let back = built(fs, opts, &model).await;
    let message = AgentMessage::new(Sender::Agent(MAIN_AGENT.into()), "scout", MSG);
    let said = back.subagents().deliver(message.with_wake_up(true));
    assert!(said.is_ok(), "{said:?}");
    let woke = tokio::time::timeout(Duration::from_secs(10), model.resumed.notified()).await;
    assert!(woke.is_ok(), "the scout never ran again");
    let sub = ttls(&model, |c| c.resumed);
    assert!(sub.iter().all(|t| *t == (None, HOUR)), "subagent: {sub:?}");
    back.shut_down().await;
}
