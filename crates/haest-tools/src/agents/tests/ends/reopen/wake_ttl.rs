//! T154 (Q7): with `subagent_wake_minutes` unset, a kept member's cache is
//! cold 30 seconds before the lifetime its last model call cached its
//! history for: 4m30s on the default five-minute plan, 59m30s on an hour's.
//! A plan that caches no history needs no flag at any idle time, whatever
//! the setting; a set one overrides the lifetime. On paused time.

use std::time::Duration;

use haest_core::cache::{CachePlan, CacheTtl};
use serde_json::json;
use tokio::time::sleep;

use super::{
    super::super::support::{Rig, agent},
    MSG, NAME, answers,
    wake::{main_sends_later, wake_after},
};
use crate::agents::{AgentError, MAIN_AGENT, SubagentCaps};

/// Whether main's message, sent `idle` after the member ended, was refused
/// for a cold cache, under `caps` and every agent's requests planned `plan`.
async fn refused_after(idle: Duration, caps: SubagentCaps, plan: CachePlan) -> bool {
    let mut r = Rig::new(main_sends_later(&json!({})), answers(), caps);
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
