//! What an agent caches and routes by: its options' cache policy and
//! routing key, else its deps', the conversation's.

use crate::{
    Agent, AgentDeps, AgentOptions, SharedDeps, ShutWorkspace, Tools,
    agent::test_support::collect,
    cache::{CachePlan, CacheTtl},
    testing::{ScriptedProvider, text_answer},
};

#[tokio::test]
async fn the_cache_policy_and_routing_key_ride_on_every_model_call() {
    let p = ScriptedProvider::new([text_answer("hi"), text_answer("hi again")]);
    let shared = SharedDeps::new(p.resolver(), "/", ShutWorkspace);
    let opts = AgentOptions::new("scripted:m")
        .with_cache_policy(CachePlan::standard(CacheTtl::OneHour))
        .with_routing_key("session-1");
    let mut agent = Agent::new(AgentDeps::new(shared, Tools::new(), "sys"), opts);
    collect(&mut agent, "hello").await;
    agent.set_cache_policy(CachePlan::none().with_history(CacheTtl::FiveMinutes));
    agent.set_routing_key("session-2");
    collect(&mut agent, "again").await;
    let sent: Vec<_> = (p.requests().into_iter())
        .map(|r| (r.cache.system, r.cache.history, r.routing_key))
        .collect();
    let hour = Some(CacheTtl::OneHour);
    assert_eq!(
        sent,
        [
            (hour, hour, Some("session-1".to_string())),
            (
                None,
                Some(CacheTtl::FiveMinutes),
                Some("session-2".to_string())
            ),
        ]
    );
    assert_eq!(agent.last_cache_plan(), Some(&p.requests()[1].cache));
}

/// T143: every agent on deps that name the conversation's routing key
/// sends that key as it is, a subagent with its agent beside it: its name
/// from its options, else its deps' id. An agent's own key, from its
/// options, wins over the deps'.
#[tokio::test]
async fn every_agent_of_a_conversation_routes_and_a_subagent_names_itself() {
    let mut sent = Vec::new();
    for (subagent, name, own) in [
        (None, None, None),
        (Some("haest-helper-1-x"), None, None),
        (Some("haest-helper-1-x"), Some("helper-1"), None),
        (None, None, Some("mine")),
    ] {
        let p = ScriptedProvider::new([text_answer("hi")]);
        let shared =
            SharedDeps::new(p.resolver(), "/", ShutWorkspace).with_routing_key("session-1");
        assert_eq!(shared.routing_key(), Some("session-1"));
        let mut deps = AgentDeps::new(shared, Tools::new(), "sys");
        if let Some(id) = subagent {
            deps = deps.with_subagent(id);
        }
        let mut opts = AgentOptions::new("scripted:m");
        if let Some(name) = name {
            opts = opts.with_agent(name);
        }
        if let Some(key) = own {
            opts = opts.with_routing_key(key);
        }
        let mut agent = Agent::new(deps, opts);
        collect(&mut agent, "hello").await;
        assert_eq!(agent.routing_key(), p.requests()[0].routing_key.as_deref());
        sent.push(p.requests()[0].agent_routing_key());
    }
    let key = |k: &str| Some(k.to_string());
    assert_eq!(
        sent,
        [
            key("session-1"),
            key("session-1/haest-helper-1-x"),
            key("session-1/helper-1"),
            key("mine"),
        ]
    );
}

/// Deps that name no routing key send none, a subagent's included.
#[tokio::test]
async fn no_routing_key_anywhere_sends_none() {
    let p = ScriptedProvider::new([text_answer("hi")]);
    let shared = SharedDeps::new(p.resolver(), "/", ShutWorkspace);
    let deps = AgentDeps::new(shared, Tools::new(), "sys").with_subagent("helper-1");
    let mut agent = Agent::new(deps, AgentOptions::new("scripted:m"));
    collect(&mut agent, "hello").await;
    assert_eq!(agent.routing_key(), None);
    assert_eq!(p.requests()[0].agent_routing_key(), None);
}

/// T152: every agent built on deps that name the conversation's cache
/// policy plans its requests with it, a subagent's included; an agent's own
/// policy, from its options, wins over the deps'.
#[tokio::test]
async fn every_agent_of_a_conversation_caches_by_its_policy_unless_it_names_its_own() {
    let mut sent = Vec::new();
    for (subagent, own) in [
        (None, None),
        (Some("helper-1"), None),
        (Some("helper-1"), Some(CachePlan::none())),
    ] {
        let p = ScriptedProvider::new([text_answer("hi")]);
        let shared = SharedDeps::new(p.resolver(), "/", ShutWorkspace)
            .with_cache_policy(CachePlan::standard(CacheTtl::OneHour));
        assert!(shared.cache_policy().is_some());
        let mut deps = AgentDeps::new(shared, Tools::new(), "sys");
        if let Some(id) = subagent {
            deps = deps.with_subagent(id);
        }
        let mut opts = AgentOptions::new("scripted:m");
        if let Some(plan) = own {
            opts = opts.with_cache_policy(plan);
        }
        let mut agent = Agent::new(deps, opts);
        collect(&mut agent, "hello").await;
        sent.push(p.requests()[0].cache.history);
    }
    let hour = Some(CacheTtl::OneHour);
    assert_eq!(sent, [hour, hour, None]);
}

/// Deps that name no cache policy leave an agent on the default plan.
#[tokio::test]
async fn no_cache_policy_anywhere_is_the_default_plan() {
    let p = ScriptedProvider::new([text_answer("hi")]);
    let shared = SharedDeps::new(p.resolver(), "/", ShutWorkspace);
    assert!(shared.cache_policy().is_none());
    let deps = AgentDeps::new(shared, Tools::new(), "sys").with_subagent("helper-1");
    let mut agent = Agent::new(deps, AgentOptions::new("scripted:m"));
    collect(&mut agent, "hello").await;
    let default = CachePlan::default().history;
    assert_eq!(p.requests()[0].cache.history, default);
}
