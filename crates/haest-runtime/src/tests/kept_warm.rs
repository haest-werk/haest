//! T154 (Q8): an idle session keeps a kept subagent's prompt cache warm on
//! the same tick as main's, as the `[cache]` setting says, and the pings'
//! spend is the conversation's.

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
    testing::{text_answer, tool_answer},
};
use haest_session::{Hub, Input, start};
use haest_settings::{BuiltinTools, CacheSettings, Settings};
use serde_json::json;

use crate::{
    BuildOptions, HubUi, RuntimeInputs, World, build,
    testkit::{Deny, unnudged},
};

/// What one pre-warm costs.
const PING_USD: f64 = 0.01;

/// Main starts the scout in the foreground, then answers "ok"; the scout
/// answers "done". Every request may be a pre-warm: main's writes the cache
/// (so its own keep-warm stops at once), the scout's reads it.
#[derive(Clone, Default)]
struct Model {
    sub_pings: Arc<Mutex<usize>>,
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
        let answer = match (req.prewarm, subagent) {
            (true, true) => {
                *self.sub_pings.lock().unwrap() += 1;
                ping(1_000, 0)
            }
            (true, false) => ping(0, 1_000),
            (false, true) => text_answer("done"),
            (false, false) if calls == 0 => {
                let spawn = json!({"description": "scout", "name": "scout", "prompt": "look"});
                tool_answer(&[("c1", "Agent", spawn)])
            }
            (false, false) => text_answer("ok"),
        };
        Box::pin(stream::once(async move { ProviderEvent::Done(answer) }))
    }
}

#[tokio::test(start_paused = true)]
async fn an_idle_session_keeps_a_kept_subagents_cache_warm_on_the_conversations_spend() {
    let model = Model::default();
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
    let inputs = RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
        .with_providers(unnudged())
        .with_models(resolve);
    let hub = Hub::new("s1");
    let rt = build(
        inputs,
        HubUi::new(hub.clone()),
        Deny,
        BuildOptions::default(),
    )
    .await
    .unwrap();
    let session = start(rt, hub);
    let end = session.turn(Input::human("go")).await.unwrap();
    assert_eq!(end.error, None);
    let before = session.snapshot().await.unwrap().usd.unwrap_or(0.0);
    // 4m30s, 9m and 13m30s: three pings of the scout's; main's one wrote.
    tokio::time::sleep(Duration::from_secs(14 * 60)).await;
    assert_eq!(*model.sub_pings.lock().unwrap(), 3);
    let after = session.snapshot().await.unwrap().usd.unwrap_or(0.0);
    let cost = after - before;
    assert!(
        (cost - 4.0 * PING_USD).abs() < 1e-9,
        "main's ping and three of the scout's: {cost}"
    );
    session.close().await;
}
