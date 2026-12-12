//! A side question sends what the conversation's next turn would send, up to
//! its last message: the same system prompt, tools, effort, routing key and
//! web search, the same history, and its cache breakpoints in the same
//! places, so the provider reads what the conversation cached.

use super::ask;
use crate::{
    Agent, AgentDeps, AgentOptions, SharedDeps, ShutWorkspace, Tools,
    agent::test_support::{Opts, agent_with},
    cache::{CachePlan, CacheTtl},
    events::LoopEvent,
    messages::StopReason,
    provider::{Effort, WebSearchEngine, WebSearchOptions},
    testing::{ScriptedProvider, text_answer},
};

/// T143: a subagent's side question goes as its turns go: the
/// conversation's routing key and the subagent's name, from its view.
#[tokio::test]
async fn a_subagents_side_request_names_it_as_its_turns_do() {
    let provider = ScriptedProvider::new([text_answer("ok"), text_answer("side")]);
    let shared = SharedDeps::new(provider.resolver(), "/", ShutWorkspace).with_routing_key("s-1");
    let deps = AgentDeps::new(shared, Tools::new(), "sys");
    let mut agent = Agent::new(deps, AgentOptions::new("scripted:m").with_agent("helper-1"));
    let turn = agent.run("hello", &mut Vec::<LoopEvent>::new()).await;
    assert_eq!(turn.stop_reason, StopReason::EndTurn);
    ask(&agent.view(), "what did I say?").await.unwrap();
    let routed: Vec<_> = (provider.requests().into_iter())
        .map(|r| (r.routing_key, r.agent))
        .collect();
    let both = (Some("s-1".to_string()), Some("helper-1".to_string()));
    assert_eq!(routed, [both.clone(), both]);
}

#[tokio::test]
async fn the_side_request_is_the_next_turns_request_up_to_its_last_message() {
    let provider = ScriptedProvider::new([
        text_answer("ok"),
        text_answer("PELICAN."),
        text_answer("done"),
    ]);
    let (mut agent, _) = agent_with(&provider, Opts::default());
    agent.map_deps(|deps| deps.with_web_search(WebSearchOptions::new(WebSearchEngine::Native)));
    agent.set_effort(Some(Effort::High));
    agent.set_routing_key("conversation-1");
    // A breakpoint the policy chose besides the standard three: an hour on
    // the turn's first answer.
    agent.set_cache_policy(
        CachePlan::standard(CacheTtl::OneHour).with_message(1, CacheTtl::OneHour),
    );
    let mut events = Vec::<LoopEvent>::new();
    let first = (agent.run("Remember the word PELICAN. Reply only: ok", &mut events)).await;
    assert_eq!(first.stop_reason, StopReason::EndTurn);
    ask(&agent.view(), "Which word did I ask you to remember?")
        .await
        .unwrap();
    let next = agent.run("Now forget it.", &mut events).await;
    assert_eq!(next.stop_reason, StopReason::EndTurn);

    let sent = provider.requests();
    let (side, next) = (&sent[1], &sent[2]);
    assert_eq!(side.system, next.system);
    assert!(!next.tools.is_empty(), "the turn offers its tools");
    assert_eq!(side.tools, next.tools);
    assert_eq!(side.tool_baseline, next.tool_baseline);
    assert_eq!(side.web_search, next.web_search);
    assert!(side.web_search.is_some());
    assert_eq!(side.effort, next.effort);
    assert_eq!(side.routing_key, next.routing_key);
    assert_eq!(side.max_tokens, next.max_tokens);
    assert_eq!(side.messages.len(), next.messages.len());
    let history = next.messages.len() - 1;
    assert_eq!(
        side.messages[..history],
        next.messages[..history],
        "the conversation, message for message"
    );
    assert_eq!(side.cache, next.cache, "the breakpoints in the same places");
    assert_eq!(side.cache.messages, [(1, CacheTtl::OneHour)]);
    assert_eq!(agent.history().len(), 4, "the side question kept nothing");
}
