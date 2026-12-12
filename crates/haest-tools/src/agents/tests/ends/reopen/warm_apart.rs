//! T154 re-review NS1, NS3, NS6, NC5: each kept member's idle ticks run
//! apart from every other's and from the hub's life. A ping that hangs, or
//! one that panics, holds up no other member; a hung one is cut at its
//! cache's expiry. A conversation dropped while a ping is out frees its hub
//! at once. A provider that takes no pre-warm is told once per conversation,
//! not once per turn of the member. On paused time.

use std::{
    sync::{Arc, Mutex, atomic::AtomicU64},
    time::Duration,
};

use futures::stream;
use haest_core::{
    AgentHooks, AssistantMessage, Provider, ProviderEvent, ProviderRequest, ProviderStream,
    StopReason, Usage, cache::PrewarmRefused, provider::ProviderRef, testing::text_answer,
};
use haest_settings::CacheSettings;
use serde_json::json;
use tokio::time::{Instant, sleep};
use tokio_util::sync::CancellationToken;

use super::{
    super::super::{
        fake::Host,
        support::{Rig, Script, agent, call, now, say, wall_clock},
    },
    MSG, answers,
    wake::Priced,
    warm::{HOUR, keep_warm, priced},
};
use crate::agents::{AgentDirectory, AgentMessage, MAIN_AGENT, SubagentCaps};

/// What member `a`'s pre-warm does.
#[derive(Clone, Copy)]
enum APing {
    /// Waits until it is cancelled (a half-open connection).
    Hangs,
    /// Panics (a bug).
    Panics,
}

/// A pre-warm that went out: whose (its request's `agent`), and its cancel.
type Ping = (Option<String>, CancellationToken);

/// The members' model: a turn answers "done", a pre-warm reads the cache,
/// but `a`'s does what [`APing`] says; with `refuses`, it takes no pre-warm.
#[derive(Clone, Default)]
struct Model {
    a_ping: Option<APing>,
    refuses: bool,
    pings: Arc<Mutex<Vec<Ping>>>,
}

impl Model {
    /// How many pre-warms of `name`'s went out.
    fn pings_of(&self, name: &str) -> usize {
        let pings = self.pings.lock().unwrap();
        (pings.iter())
            .filter(|(a, _)| a.as_deref() == Some(name))
            .count()
    }

    /// Whether `name`'s first pre-warm was cancelled.
    fn first_ping_cancelled(&self, name: &str) -> bool {
        let pings = self.pings.lock().unwrap();
        let first = pings.iter().find(|(a, _)| a.as_deref() == Some(name));
        first.is_some_and(|(_, cancel)| cancel.is_cancelled())
    }
}

fn done(m: AssistantMessage) -> ProviderStream {
    Box::pin(stream::once(async move { ProviderEvent::Done(m) }))
}

impl Provider for Model {
    fn id(&self) -> &str {
        "fake"
    }
    fn check_prewarm(&self, _req: &ProviderRequest) -> Result<(), PrewarmRefused> {
        if self.refuses {
            let provider = "fake".to_string();
            return Err(PrewarmRefused::Unsupported { provider });
        }
        Ok(())
    }
    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        if !req.prewarm {
            return done(text_answer("done"));
        }
        let cancel = req.cancel.clone();
        (self.pings.lock().unwrap()).push((req.agent.clone(), cancel.clone()));
        let of_a = req.agent.as_deref() == Some("a");
        match self.a_ping.filter(|_| of_a) {
            Some(APing::Panics) => panic!("a's ping panics"),
            Some(APing::Hangs) => Box::pin(stream::once(async move {
                cancel.cancelled().await;
                let mut m = AssistantMessage::start("fake", "m");
                m.stop_reason = StopReason::Aborted;
                ProviderEvent::Done(m)
            })),
            None => {
                let mut m = AssistantMessage::start("fake", "m");
                m.stop_reason = StopReason::MaxTokens;
                m.usage = Usage::default().with_cost_usd(0.01);
                m.usage.cache_read = 1_000;
                done(m)
            }
        }
    }
}

/// Main starts `a`, then `b`, each in the foreground, then answers "ok".
fn starts_a_then_b() -> Script {
    let spawn = |name: &str| {
        let brief = json!({"description": name, "name": name, "prompt": "p"});
        call(&format!("m-{name}"), "Agent", brief)
    };
    let (a, b) = (spawn("a"), spawn("b"));
    now(move |_, n| match n {
        0 => vec![a.clone()],
        1 => vec![b.clone()],
        _ => say("ok"),
    })
}

/// The diagnostic log's lines.
#[derive(Default)]
struct Log(Mutex<Vec<String>>);

impl haest_core::tool::ToolServices for Log {
    fn debug(&self, message: &str) {
        self.0.lock().unwrap().push(message.to_string());
    }
}

/// What the human was warned of.
#[derive(Default)]
struct Warned(Mutex<Vec<String>>);

impl AgentHooks for Warned {
    fn on_warning(&self, text: &str) {
        self.0.lock().unwrap().push(text.to_string());
    }
}

/// A conversation whose members run on `model` under `cache`, priced, on a
/// wall clock that follows paused time, its log and warnings kept.
fn rig(model: &Model, main: Script, cache: CacheSettings) -> (Rig, Arc<Log>, Arc<Warned>) {
    let host = Host {
        sub_model: Some(ProviderRef::new(model.clone())),
        ..Host::default()
    };
    let mut r = Rig::with_host(main, answers(), SubagentCaps::default(), host);
    let (log, warned) = (Arc::new(Log::default()), Arc::new(Warned::default()));
    let (start, slept) = (Instant::now(), Arc::new(AtomicU64::new(0)));
    let (l, w) = (log.clone(), warned.clone());
    r.adjust(move |deps| {
        deps.with_facts(Priced(priced()))
            .with_cache_policy(cache.clone())
            .with_clock(wall_clock(start, &slept))
            .with_services(l.clone())
            .with_hooks(w.clone())
    });
    (r, log, warned)
}

/// `a`'s ping hangs: `b` is pinged beside it all the same, and `a`'s is cut
/// when `a`'s cache expires (NS3).
#[tokio::test(start_paused = true)]
async fn a_hung_ping_holds_up_no_other_member_and_is_cut_at_its_caches_expiry() {
    let model = Model {
        a_ping: Some(APing::Hangs),
        ..Model::default()
    };
    let (mut r, _, _) = rig(&model, starts_a_then_b(), keep_warm(HOUR));
    r.turn("go").await;
    sleep(Duration::from_secs(4 * 60 + 31)).await;
    assert_eq!(model.pings_of("b"), 1, "b is pinged beside a's hung ping");
    assert!(!model.first_ping_cancelled("a"), "a's cache still lives");
    sleep(Duration::from_secs(30)).await;
    assert!(model.first_ping_cancelled("a"), "cut at a's cache's expiry");
    sleep(Duration::from_secs(5 * 60)).await;
    assert_eq!(model.pings_of("a"), 1, "the cut is not tried again");
}

/// `a`'s ping panics: that is logged, naming `a`, and `b` goes on being
/// kept warm (NC5).
#[tokio::test(start_paused = true)]
async fn a_ping_that_panics_is_logged_and_holds_up_no_other_member() {
    let model = Model {
        a_ping: Some(APing::Panics),
        ..Model::default()
    };
    let (mut r, log, _) = rig(&model, starts_a_then_b(), keep_warm(HOUR));
    r.turn("go").await;
    sleep(Duration::from_secs(9 * 60 + 1)).await;
    assert_eq!(model.pings_of("b"), 2, "b pinged at 4m30s and 9m");
    let lines = log.0.lock().unwrap();
    let said = lines
        .iter()
        .any(|l| l.contains("\"a\"") && l.contains("panicked"));
    assert!(said, "{lines:?}");
}

/// The conversation is dropped while `a`'s ping is out: its hub is freed at
/// once, not held by the tick, and the ping is stopped (NS1).
#[tokio::test(start_paused = true)]
async fn a_conversation_dropped_mid_ping_frees_its_hub_at_once() {
    let model = Model {
        a_ping: Some(APing::Hangs),
        ..Model::default()
    };
    let (mut r, _, _) = rig(&model, starts_a_then_b(), keep_warm(HOUR));
    r.turn("go").await;
    sleep(Duration::from_secs(4 * 60 + 31)).await;
    assert_eq!(model.pings_of("a"), 1, "a's ping is out");
    let hub = r.hub.downgrade();
    drop(r);
    assert!(hub.upgrade().is_none(), "the tick in flight holds the hub");
    sleep(Duration::from_millis(1)).await;
    assert!(model.first_ping_cancelled("a"), "the ping was stopped");
}

/// Main starts `a`, then answers "ok".
fn starts_a() -> Script {
    let brief = json!({"description": "a", "name": "a", "prompt": "p"});
    let spawn = call("m-a", "Agent", brief);
    now(move |_, n| match n {
        0 => vec![spawn.clone()],
        _ => say("ok"),
    })
}

/// `a`'s provider takes no pre-warm: the human is told once, at its first
/// idle tick, not again after each of its turns (NS6).
#[tokio::test(start_paused = true)]
async fn a_provider_that_takes_no_pre_warm_is_told_once_per_conversation() {
    let model = Model {
        refuses: true,
        ..Model::default()
    };
    let (mut r, _, warned) = rig(&model, starts_a(), keep_warm(HOUR));
    let told = |w: &Warned| {
        let w = w.0.lock().unwrap();
        w.iter().filter(|t| t.contains("Keep-warm is off")).count()
    };
    r.turn("go").await;
    sleep(Duration::from_secs(4 * 60 + 31)).await;
    assert_eq!(told(&warned), 1, "told at its first tick");
    let woken = AgentMessage::new(agent(MAIN_AGENT), "a", MSG).with_wake_up(true);
    assert!(r.hub.deliver(woken).is_ok());
    assert!(r.hub.settled(Duration::from_secs(60)).await);
    sleep(Duration::from_secs(10 * 60)).await;
    assert_eq!(told(&warned), 1, "not told again after its next turn");
}
