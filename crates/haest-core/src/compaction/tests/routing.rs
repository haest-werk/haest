//! T143: both summary requests go where the agent's loop requests go: the
//! conversation's routing key and the agent that sends them. A gateway
//! that routes by a session header refuses a request without the key.

use super::*;
use crate::{AgentDeps, AgentOptions, SharedDeps, ShutWorkspace, Tools};

#[tokio::test]
async fn a_subagents_summaries_carry_the_conversations_key_and_its_name() {
    // The warm summary answers with a call, so the cold one runs too.
    let p = ScriptedProvider::new([
        tool_answer(&[("x", "Echo", json!({}))]),
        text_answer("COLD"),
    ]);
    let shared = SharedDeps::new(p.resolver(), "/", ShutWorkspace).with_routing_key("session-1");
    let deps = AgentDeps::new(shared, Tools::new(), "sys").with_subagent("haest-helper-1-x");
    let opts = (AgentOptions::new("scripted:m").with_history(history())).with_agent("helper-1");
    let mut agent = Agent::new(deps, opts);
    let res = compact(&mut agent, &CancellationToken::new(), &CFG)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(res.path, SummaryPath::Cold);
    let keys: Vec<_> = (p.requests().into_iter())
        .map(|r| (r.routing_key, r.agent))
        .collect();
    let both = (Some("session-1".to_string()), Some("helper-1".to_string()));
    assert_eq!(keys, [both.clone(), both]);
}
