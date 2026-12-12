//! T143: a subagent's requests carry the conversation's routing key as it
//! is, and the subagent's name (stable for the conversation, across a
//! restart) as the agent that sends them. A member on deps of its own with
//! no key routes by the conversation's. T152: the same for the
//! conversation's cache policy.

use std::sync::Arc;

use haest_core::{
    cache::{CachePlan, CacheTtl},
    testing::{ScriptedProvider, text_answer},
};
use serde_json::json;

use super::{
    caps,
    fake::Host,
    lifecycle::Lifecycle,
    support::{Rig, now, say, spawns},
};

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_routes_by_the_conversations_key_and_its_name() {
    for fresh_deps in [false, true] {
        // Its answer, and spares for its quiet nudge.
        let sub = Arc::new(ScriptedProvider::new((0..4).map(|_| text_answer("done"))));
        let lifecycle = Lifecycle {
            fresh_deps,
            ..Lifecycle::default()
        };
        let host = Host {
            lifecycle: Some(Arc::new(lifecycle)),
            sub_model: Some(sub.clone().into()),
            ..Host::default()
        };
        let spawn = spawns(json!({"description": "scout", "prompt": "p"}), "ok");
        let mut r = Rig::with_host(spawn, now(|_, _| say("x")), caps(), host);
        r.adjust(|d| d.with_routing_key("session-1"));
        r.turn("go").await;
        let sent = sub.requests();
        assert!(!sent.is_empty(), "fresh deps: {fresh_deps}");
        for req in sent {
            let routed = (req.routing_key.as_deref(), req.agent.as_deref());
            assert_eq!(
                routed,
                (Some("session-1"), Some("scout-1")),
                "fresh deps: {fresh_deps}"
            );
        }
    }
}

/// A member caches by the conversation's policy, on the conversation's deps
/// and on deps of its own that name none.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_caches_by_the_conversations_policy() {
    for fresh_deps in [false, true] {
        let sub = Arc::new(ScriptedProvider::new((0..4).map(|_| text_answer("done"))));
        let lifecycle = Lifecycle {
            fresh_deps,
            ..Lifecycle::default()
        };
        let host = Host {
            lifecycle: Some(Arc::new(lifecycle)),
            sub_model: Some(sub.clone().into()),
            ..Host::default()
        };
        let spawn = spawns(json!({"description": "scout", "prompt": "p"}), "ok");
        let mut r = Rig::with_host(spawn, now(|_, _| say("x")), caps(), host);
        r.adjust(|d| d.with_cache_policy(CachePlan::none().with_history(CacheTtl::OneHour)));
        r.turn("go").await;
        let sent = sub.requests();
        assert!(!sent.is_empty(), "fresh deps: {fresh_deps}");
        for req in sent {
            let plan = (req.cache.system, req.cache.history);
            assert_eq!(
                plan,
                (None, Some(CacheTtl::OneHour)),
                "fresh deps: {fresh_deps}"
            );
        }
    }
}
