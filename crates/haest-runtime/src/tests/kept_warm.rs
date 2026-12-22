//! T154 (Q8): a kept subagent's prompt cache is kept warm as the `[cache]`
//! setting says, on a task of its hub's own, whatever the session is doing:
//! idle, inside one of main's turns, or held (a line prompt waiting). The
//! pings' spend is the conversation's, and the task ends with the
//! conversation (T154 review S1, S2, C9). On paused time.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::stream;
use haest_core::{
    AssistantMessage, Message, ModelError, Provider, ProviderEvent, ProviderRequest,
    ProviderStream, ResolvedModel, StopReason, Usage,
    cache::PrewarmRefused,
    caps::SubagentCaps,
    fs::MemFs,
    testing::{FakeWallClock, text_answer, tool_answer},
};
use haest_session::{Hub, Input, SessionHandle, start};
use haest_settings::{BuiltinTools, CacheSettings, Settings};
use serde_json::json;
use tokio::time::sleep;

use super::idle::time_passes;
use crate::{BuildOptions, HubUi, Runtime, RuntimeInputs, World, build, testkit::Deny};

/// What one pre-warm costs.
const PING_USD: f64 = 0.01;

/// Main starts the scout (in the background when `background`), then
/// answers "ok" after `main_takes`; the scout answers "done" after
/// `scout_takes`. Every request may be a pre-warm: main's writes the cache
/// (so its own keep-warm stops at once), the scout's reads it.
#[derive(Clone, Default)]
struct Model {
    sub_pings: Arc<Mutex<usize>>,
    background: bool,
    main_takes: Duration,
    scout_takes: Duration,
}

/// A pre-warm's answer that read `read` tokens and wrote `wrote`.
fn ping(read: u64, wrote: u64) -> AssistantMessage {
    let mut m = AssistantMessage::start("scripted", "m");
    m.stop_reason = StopReason::MaxTokens;
    m.usage = Usage::default().with_cost_usd(PING_USD);
    (m.usage.cache_read, m.usage.cache_write) = (read, wrote);
    m
}

impl Provider for Model {
    fn id(&self) -> &str {
        "scripted"
    }

    fn check_prewarm(&self, _req: &ProviderRequest) -> Result<(), PrewarmRefused> {
        Ok(())
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        let subagent = req.system.contains("# You are a subagent");
        let calls = (req.messages.iter())
            .filter(|m| matches!(m, Message::Assistant(_)))
            .count();
        let (answer, takes) = match (req.prewarm, subagent) {
            (true, true) => {
                *self.sub_pings.lock().unwrap() += 1;
                (ping(1_000, 0), Duration::ZERO)
            }
            (true, false) => (ping(0, 1_000), Duration::ZERO),
            (false, true) => (text_answer("done"), self.scout_takes),
            (false, false) if calls == 0 => {
                let spawn = json!({"description": "scout", "name": "scout", "prompt": "look",
                    "run_in_background": self.background});
                (tool_answer(&[("c1", "Agent", spawn)]), Duration::ZERO)
            }
            (false, false) => (text_answer("ok"), self.main_takes),
        };
        Box::pin(stream::once(async move {
            sleep(takes).await;
            ProviderEvent::Done(answer)
        }))
    }
}

impl Model {
    fn pings(&self) -> usize {
        *self.sub_pings.lock().unwrap()
    }
}

/// A runtime whose every model is `model`, the scout kept warm.
async fn runtime(model: &Model) -> Runtime<HubUi> {
    let settings = Settings {
        model_spec: "anthropic:claude-opus-5-5".into(),
        subagent_model_spec: Some("anthropic:claude-haiku-5-5".into()),
        agents: true,
        subagents: SubagentCaps::default(),
        cache: CacheSettings {
            keep_warm: true,
            ..CacheSettings::default()
        },
        approvals: false,
        tools: BuiltinTools::NONE,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    };
    let served = model.clone();
    let resolve = move |spec: &str| match spec.split_once(':') {
        Some((_, id)) => Ok(ResolvedModel::new(served.clone(), id)),
        None => Err(ModelError::BadSpec { spec: spec.into() }),
    };
    let inputs =
        RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new()))).with_models(resolve);
    build(
        inputs,
        HubUi::new(Hub::new("s1")),
        Deny,
        BuildOptions::default(),
    )
    .await
    .unwrap()
}

/// A session over [`runtime`], after main's first turn.
async fn after_a_turn(model: &Model) -> SessionHandle<Runtime<HubUi>> {
    let session = start(runtime(model).await, Hub::new("s1"));
    let end = session.turn(Input::human("go")).await.unwrap();
    assert_eq!(end.error, None);
    session
}

#[tokio::test(start_paused = true)]
async fn an_idle_session_keeps_a_kept_subagents_cache_warm_on_the_conversations_spend() {
    let wall = FakeWallClock::install(1_800_000_000_000);
    let model = Model::default();
    let session = after_a_turn(&model).await;
    let before = session.snapshot().await.unwrap().usd.unwrap_or(0.0);
    // 4m30s, 9m and 13m30s: three pings of the scout's; main's one wrote.
    time_passes(&wall, 14 * 60).await;
    assert_eq!(model.pings(), 3);
    let after = session.snapshot().await.unwrap().usd.unwrap_or(0.0);
    let cost = after - before;
    assert!(
        (cost - 4.0 * PING_USD).abs() < 1e-9,
        "main's ping and three of the scout's: {cost}"
    );
    session.close().await;
}

/// The scout is kept as main's turn goes on for six more minutes: its cache
/// is pinged at 4m30s, inside that turn, not left to expire at 5m.
#[tokio::test(start_paused = true)]
async fn a_kept_subagent_is_kept_warm_while_main_takes_a_long_turn() {
    let model = Model {
        main_takes: Duration::from_secs(6 * 60),
        ..Model::default()
    };
    let session = after_a_turn(&model).await;
    assert_eq!(model.pings(), 1, "pinged at 4m30s, during main's turn");
    session.close().await;
}

/// The scout runs in the background and ends while the session is held (a
/// line prompt waits for the human): it is kept warm all the same.
#[tokio::test(start_paused = true)]
async fn a_subagent_kept_while_the_session_is_held_is_kept_warm() {
    let model = Model {
        background: true,
        scout_takes: Duration::from_secs(10),
        ..Model::default()
    };
    let session = after_a_turn(&model).await;
    let hold = session.hold().await.unwrap();
    // Kept at 10s; pinged at 4m40s, 9m10s and 13m40s.
    sleep(Duration::from_secs(14 * 60)).await;
    assert_eq!(model.pings(), 3);
    drop(hold);
    session.close().await;
}

/// A conversation that is closed and dropped takes its subagents' warm
/// tasks with it: the kept scout's cache is never pinged after (T154 review C9).
#[tokio::test(start_paused = true)]
async fn a_closed_conversation_keeps_no_subagent_warm() {
    let model = Model::default();
    let session = after_a_turn(&model).await;
    session.close().await;
    drop(session);
    sleep(Duration::from_secs(30 * 60)).await;
    assert_eq!(model.pings(), 0, "the hub outlived its conversation");
}
