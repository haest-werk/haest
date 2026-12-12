//! T154 (Q7): with `subagent_wake_minutes` unset, a kept member's cache is
//! cold 30 seconds before the lifetime its last model call cached its
//! history for: 4m30s on the default five-minute plan, 59m30s on an hour's.
//! A plan that caches no history needs no flag at any idle time, whatever
//! the setting; a set one overrides the lifetime. On paused time.

use std::{
    sync::{Arc, atomic::AtomicU64},
    time::Duration,
};

use haest_core::{
    Provider, ProviderRequest, ProviderStream,
    cache::{CachePlan, CacheTtl},
    provider::ProviderRef,
    testing::{ScriptedProvider, text_answer},
};
use serde_json::json;
use tokio::time::{Instant, sleep};

use super::{
    super::super::{
        fake::Host,
        support::{Rig, Script, agent, say, wall_clock},
    },
    MSG, NAME, answers,
    wake::{main_sends_later, wake_after},
};
use crate::agents::{AgentError, MAIN_AGENT, SubagentCaps, SubagentParent};

/// Whether main's message, sent `idle` after the member ended, was refused
/// for a cold cache, under `caps` and every agent's requests planned `plan`.
async fn refused_after(idle: Duration, caps: SubagentCaps, plan: CachePlan) -> bool {
    refused_on(idle, caps, plan, Host::default()).await
}

/// [`refused_after`], its member on `host`'s model.
async fn refused_on(idle: Duration, caps: SubagentCaps, plan: CachePlan, host: Host) -> bool {
    let mut r = Rig::with_host(main_sends_later(&json!({})), answers(), caps, host);
    r.adjust(move |deps| deps.with_cache_policy(plan.clone()));
    r.turn("go").await;
    sleep(idle).await;
    let said = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    matches!(said, Err(AgentError::NeedsWakeUp { .. }))
}

const MS: Duration = Duration::from_millis(1);

/// Unset, the default plan (five minutes everywhere): hot at exactly 4m30s,
/// cold a millisecond later.
#[tokio::test(start_paused = true)]
async fn unset_the_threshold_is_the_default_caches_lifetime_less_half_a_minute() {
    let at = Duration::from_secs(270);
    let plan = CachePlan::default;
    assert!(!refused_after(at, SubagentCaps::default(), plan()).await);
    assert!(refused_after(at + MS, SubagentCaps::default(), plan()).await);
}

/// Unset, an hour's history cache: hot at 59m30s, cold a millisecond later.
#[tokio::test(start_paused = true)]
async fn unset_an_hours_history_cache_makes_the_threshold_59m30s() {
    let at = Duration::from_secs(59 * 60 + 30);
    let hour = || CachePlan::standard(CacheTtl::OneHour);
    assert!(!refused_after(at, SubagentCaps::default(), hour()).await);
    assert!(refused_after(at + MS, SubagentCaps::default(), hour()).await);
}

/// A plan that caches the system prompt but no history: a resume reads the
/// whole history at full price at any time, so nothing is lost by waiting
/// and no flag is asked, unset or set.
#[tokio::test(start_paused = true)]
async fn history_off_never_needs_the_flag_whatever_the_setting() {
    let day = Duration::from_secs(24 * 3600);
    let off = || CachePlan::none().with_system(CacheTtl::FiveMinutes);
    assert!(!refused_after(day, SubagentCaps::default(), off()).await);
    let set = wake_after(Duration::from_secs(60));
    assert!(!refused_after(day, set, off()).await);
}

/// A set `subagent_wake_minutes` wins over the lifetime: 10 minutes makes
/// a member on an hour's cache cold at 11 minutes, and keeps it hot at 9.
#[tokio::test(start_paused = true)]
async fn a_set_threshold_overrides_the_caches_lifetime() {
    let ten = || wake_after(Duration::from_secs(600));
    let hour = || CachePlan::standard(CacheTtl::OneHour);
    assert!(refused_after(Duration::from_secs(660), ten(), hour()).await);
    assert!(!refused_after(Duration::from_secs(540), ten(), hour()).await);
}

/// A model with no price row is taken as cached (T148): its history ages as
/// its plan says, so the threshold that follows the plan refuses it past
/// 4m30s, as a priced one.
#[tokio::test(start_paused = true)]
async fn a_model_with_no_price_is_cold_at_the_threshold_its_plan_gives() {
    let r = Rig::new(answers(), answers(), SubagentCaps::default());
    let facts = r.parent.deps().facts().clone();
    assert!(facts.pricing("fake:main-model").is_none(), "no price row");
    let at = Duration::from_secs(270);
    let caps = SubagentCaps::default;
    assert!(!refused_after(at, caps(), CachePlan::default()).await);
    assert!(refused_after(at + MS, caps(), CachePlan::default()).await);
}

/// A model whose provider caches by itself (OpenAI's own API): every turn
/// answers "done".
struct CachesByItself(ScriptedProvider);

impl Provider for CachesByItself {
    fn id(&self) -> &str {
        "fake"
    }
    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        self.0.push(text_answer("done"));
        self.0.stream(req)
    }
    fn caches_by_itself(&self, _model: &str) -> bool {
        true
    }
}

/// On a provider that caches by itself, a plan with no history breakpoint
/// still leaves the history cached, for the provider's own five minutes, and
/// an hour's plan does not make it longer (T154 review C4): cold past 4m30s
/// either way.
#[tokio::test(start_paused = true)]
async fn a_provider_that_caches_by_itself_is_cold_past_its_own_five_minutes() {
    let host = || Host {
        sub_model: Some(ProviderRef::new(CachesByItself(ScriptedProvider::new([])))),
        ..Host::default()
    };
    let at = Duration::from_secs(270);
    let off = || CachePlan::none().with_system(CacheTtl::FiveMinutes);
    let hour = || CachePlan::standard(CacheTtl::OneHour);
    for plan in [off, hour] {
        let caps = SubagentCaps::default;
        assert!(!refused_on(at, caps(), plan(), host()).await);
        assert!(refused_on(at + MS, caps(), plan(), host()).await);
    }
}

/// A final answer that takes two minutes: the member's cache was last used
/// as that model call started, not as its turn ended, so three minutes after
/// the end it is five minutes old, and cold (T154 re-review NS2).
#[tokio::test(start_paused = true)]
async fn a_slow_final_answer_ages_the_cache_from_when_it_was_asked() {
    let slow: Script = Box::new(|_, _| {
        Box::pin(async {
            sleep(Duration::from_secs(120)).await;
            say("done")
        })
    });
    let mut r = Rig::new(main_sends_later(&json!({})), slow, SubagentCaps::default());
    let (start, slept) = (Instant::now(), Arc::new(AtomicU64::new(0)));
    r.adjust(move |deps| deps.with_clock(wall_clock(start, &slept)));
    r.turn("go").await;
    sleep(Duration::from_secs(180)).await;
    let said = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(
        matches!(said, Err(AgentError::NeedsWakeUp { .. })),
        "{said:?}"
    );
}
