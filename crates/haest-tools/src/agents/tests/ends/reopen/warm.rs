//! T154 (Q8): a kept member's prompt cache between main's turns, under the
//! `[cache]` setting's own policy, as main's: `keep_warm` pings it within
//! `keep_warm_time` of its last model call, each ping on the conversation's
//! spend, and a member kept warm is hot (Q7); `compact_before_expire`
//! compacts it, on disk too. Its ticks end when it is let go. On paused
//! time, on a host wall clock that follows it.

use std::{
    path::Path,
    sync::{Arc, atomic::AtomicU64},
    time::Duration,
};

use haest_core::{
    AssistantMessage, Message,
    catalog::ModelPricing,
    fs::{Fs, MemFs},
    provider::ProviderRef,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use haest_settings::{CacheSettings, CompactBeforeExpire, MinContext};
use serde_json::json;
use tokio::time::{Instant, sleep};
use tokio_util::sync::CancellationToken;

use super::{
    super::super::{
        fake::Host,
        support::{CALL_USD, Rig, Script, agent, call, now, say},
    },
    MSG, NAME, answers, answers_after, reopens_once,
    wake::{Priced, main_sends_later, wall_clock},
};
use crate::agents::{
    AgentDirectory, AgentMessage, MAIN_AGENT, Sidechains, SubagentCaps, SubagentParent,
};

/// $3 in, $0.30 a read, $15 out, $3.75 a five-minute write: a ping pays.
fn priced() -> ModelPricing {
    ModelPricing::new(3.0, 0.3, 15.0).with_cache_write(3.75)
}

/// A conversation whose agents run under `cache`, every model `priced`, on a
/// wall clock that follows tokio's paused time.
fn rig(main: Script, sub: Script, caps: SubagentCaps, host: Host, cache: CacheSettings) -> Rig {
    let mut r = Rig::with_host(main, sub, caps, host);
    let (start, slept) = (Instant::now(), Arc::new(AtomicU64::new(0)));
    r.adjust(move |deps| {
        deps.with_facts(Priced(priced()))
            .with_cache_policy(cache.clone())
            .with_clock(wall_clock(start, &slept))
    });
    r
}

/// `keep_warm` on, `keep_warm_time` as given.
fn keep_warm(time: Duration) -> CacheSettings {
    CacheSettings {
        keep_warm: true,
        keep_warm_time: time,
        ..CacheSettings::default()
    }
}

const HOUR: Duration = Duration::from_secs(3600);

/// Where the compacted member is kept on disk.
const DIR: &str = "/s/1.d/agents";

/// Sleep until the hub's next idle tick, then run it; false when none was due.
async fn tick(r: &Rig) -> bool {
    let Some(at) = r.hub.next_cache_tick() else {
        return false;
    };
    let now = r.parent.deps().clock().now_ms();
    sleep(Duration::from_millis(at.saturating_sub(now))).await;
    r.hub.cache_tick(&CancellationToken::new()).await;
    true
}

fn pings(r: &Rig) -> usize {
    *r.parent.provider.sub_pings.lock().unwrap()
}

fn spent(r: &Rig) -> f64 {
    r.parent.ledger.snapshot().usd
}

/// Kept, pinged at 4m30s, 9m and 13m30s, each ping $0.01 on the
/// conversation's ledger; at 14m30s, idle far past 4m30s but pinged a minute
/// ago, it is hot: main's message resumes it with no flag.
#[tokio::test(start_paused = true)]
async fn keep_warm_pings_a_kept_member_on_the_conversations_spend_and_keeps_it_hot() {
    let caps = SubagentCaps::default();
    let mut r = rig(
        main_sends_later(&json!({})),
        answers(),
        caps,
        Host::default(),
        keep_warm(HOUR),
    );
    r.turn("go").await;
    let before = spent(&r);
    for _ in 0..3 {
        assert!(tick(&r).await, "a tick is due");
    }
    assert_eq!(pings(&r), 3);
    let cost = spent(&r) - before;
    assert!((cost - 3.0 * CALL_USD).abs() < 1e-9, "{cost}");
    sleep(Duration::from_secs(60)).await;
    let said = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(said.is_ok(), "{said:?}");
    assert_eq!(answers_after(&r, 1).await.len(), 1, "it went on");
}

/// The pings stop `keep_warm_time` after the member's last model call (10
/// minutes here): two pings, then its ticks end, and from its last ping on
/// its cache ages as an idle member's does: cold 4m30s later.
#[tokio::test(start_paused = true)]
async fn keep_warm_stops_at_keep_warm_minutes_after_the_members_last_call() {
    let caps = SubagentCaps::default();
    let ten = keep_warm(Duration::from_secs(600));
    let mut r = rig(
        main_sends_later(&json!({})),
        answers(),
        caps,
        Host::default(),
        ten,
    );
    r.turn("go").await;
    for _ in 0..3 {
        assert!(tick(&r).await, "a tick is due");
    }
    assert_eq!(pings(&r), 2, "pinged at 4m30s and 9m, not at 13m30s");
    assert_eq!(r.hub.next_cache_tick(), None, "its ticks ended");
    sleep(Duration::from_secs(30)).await;
    let said = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(said.is_err(), "5 minutes after its last ping: {said:?}");
}

/// Let go by a fresh conversation (/clear): no tick is due and none pings.
#[tokio::test(start_paused = true)]
async fn a_member_let_go_by_clear_is_not_kept_warm() {
    let caps = SubagentCaps::default();
    let mut r = rig(
        main_sends_later(&json!({})),
        answers(),
        caps,
        Host::default(),
        keep_warm(HOUR),
    );
    r.turn("go").await;
    assert!(r.hub.next_cache_tick().is_some(), "kept: a tick is due");
    r.hub.clear_kept();
    assert_eq!(r.hub.next_cache_tick(), None);
    sleep(Duration::from_secs(270)).await;
    r.hub.cache_tick(&CancellationToken::new()).await;
    assert_eq!(pings(&r), 0);
}

/// Resumed as often as it may be (once here), it is not kept after its
/// last turn: no tick is due and none pings.
#[tokio::test(start_paused = true)]
async fn a_member_resumed_as_often_as_it_may_be_is_not_kept_warm() {
    let caps = SubagentCaps {
        resumes: 1,
        ..SubagentCaps::default()
    };
    let mut r = rig(
        reopens_once(),
        answers(),
        caps,
        Host::default(),
        keep_warm(HOUR),
    );
    r.turn("go").await;
    assert_eq!(answers_after(&r, 1).await.len(), 1, "its one resume ran");
    assert_eq!(r.hub.next_cache_tick(), None);
    r.hub.cache_tick(&CancellationToken::new()).await;
    assert_eq!(pings(&r), 0);
}

/// A member kept with its agent does not keep its hub alive: its own agent
/// tools reach the hub weakly, so a conversation that is dropped frees it.
#[tokio::test(start_paused = true)]
async fn a_member_kept_with_its_agent_does_not_keep_its_hub_alive() {
    let caps = SubagentCaps::default();
    let mut r = Rig::new(main_sends_later(&json!({})), answers(), caps);
    r.turn("go").await;
    assert!(r.hub.next_cache_tick().is_some(), "kept with its agent");
    let hub = r.hub.downgrade();
    drop(r);
    assert!(hub.upgrade().is_none(), "the kept agent holds its hub");
}

/// What the member's brief says: 480,000 characters, about 120,000 tokens,
/// so a compaction that cuts it pays.
fn brief() -> String {
    "walrus ".repeat(68_572)
}

/// The member's model: seven Glob calls (16 messages, more than the 12 a
/// compaction keeps), an answer whose call read 150,000 tokens, then the
/// summary, then the resumed turn's answer.
fn compacting_model() -> ScriptedProvider {
    let globs = (0..7).map(|i| tool_answer(&[(&format!("g{i}"), "Glob", json!({"pattern": "*"}))]));
    let mut done = text_answer("done");
    done.usage.input = 150_000;
    let mut summary = text_answer("Earlier: it globbed seven times.");
    summary.usage = summary.usage.with_cost_usd(0.02);
    let answers: Vec<AssistantMessage> =
        globs.chain([done, summary, text_answer("again")]).collect();
    ScriptedProvider::new(answers)
}

/// `compact_before_expire` on: the kept member is compacted before its cache
/// expires (the summary on the conversation's spend), its history on disk is
/// the compacted one, and its resume goes on from the summary.
#[tokio::test(start_paused = true)]
async fn compact_before_expire_compacts_a_kept_member_and_its_copy_on_disk() {
    let model = compacting_model();
    let fs = Arc::new(MemFs::new());
    let host = Host {
        sub_model: Some(ProviderRef::new(model.clone())),
        sidechains: Some(Sidechains::new(fs.clone(), DIR)),
        ..Host::default()
    };
    let spawn = call(
        "m",
        "Agent",
        json!({"description": NAME, "name": NAME, "prompt": brief()}),
    );
    let main = now(move |_, n| {
        if n == 0 {
            vec![spawn.clone()]
        } else {
            say("ok")
        }
    });
    let compact = CacheSettings {
        compact_before_expire: CompactBeforeExpire::When {
            min_context: MinContext::Tokens(0),
            instructions: None,
        },
        ..CacheSettings::default()
    };
    let mut r = rig(
        main,
        now(|_, _| say("unused")),
        SubagentCaps::default(),
        host,
        compact,
    );
    r.turn("go").await;
    let before = spent(&r);
    assert!(tick(&r).await, "a tick is due");
    let cost = spent(&r) - before;
    assert!((cost - 0.02).abs() < 1e-9, "the summary's spend: {cost}");
    let path = Path::new(DIR).join(format!("{NAME}.0.json"));
    let file = String::from_utf8(fs.read(&path).await.unwrap()).unwrap();
    assert!(file.contains("Earlier: it globbed"), "on disk: the summary");
    assert!(!file.contains("walrus walrus"), "on disk: no brief");
    let woken = AgentMessage::new(agent(MAIN_AGENT), NAME, MSG).with_wake_up(true);
    assert!(r.hub.deliver(woken).is_ok());
    assert_eq!(answers_after(&r, 1).await.len(), 1, "it went on");
    let resumed = model.requests().pop().unwrap();
    let text = |m: &Message| matches!(m, Message::User(u) if u.content.contains("walrus walrus"));
    assert!(!resumed.messages.iter().any(text), "the brief was cut");
    assert!(resumed.messages.len() < 16, "{}", resumed.messages.len());
}
