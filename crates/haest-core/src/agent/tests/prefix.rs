//! How much of the context the system prompt and the tools take: estimated
//! on the request as it went out, scaled by how that request measured.

use crate::{
    Agent,
    agent::test_support::{self, Opts},
    caps::estimate_request_tokens,
    events::LoopEvent,
    messages::AssistantMessage,
    testing::{ScriptedProvider, text_answer},
};

/// An answer whose call measured `input` tokens.
fn measured(input: u64) -> AssistantMessage {
    let mut answer = text_answer("ok");
    answer.usage.input = input;
    answer
}

async fn after_a_turn(answer: AssistantMessage) -> (Agent, ScriptedProvider) {
    let provider = ScriptedProvider::new([answer]);
    let (mut agent, _) = test_support::agent_with(&provider, Opts::default());
    assert_eq!(agent.prefix_tokens(), None, "no call, nothing to say");
    let _ = agent.run("hello", &mut Vec::<LoopEvent>::new()).await;
    (agent, provider)
}

/// Unmeasured, the prompt and tools are what the request sent, at ~4
/// characters a token.
#[tokio::test]
async fn unmeasured_the_prefix_is_the_request_s_own_estimate() {
    let (agent, provider) = after_a_turn(measured(0)).await;
    let req = &provider.requests()[0];
    let prefix = agent.prefix_tokens().expect("a call ran");
    let tokens = |chars: usize| (chars as u64).div_ceil(4);
    let tools = serde_json::to_string(req.sent_tools()).unwrap();
    assert_eq!(prefix.system, tokens(req.system.chars().count()));
    assert_eq!(prefix.tools, tokens(tools.chars().count()));
    assert!(prefix.system > 0 && prefix.tools > 0, "{prefix:?}");
}

/// A call that measured twice its estimate doubles the prefix too.
#[tokio::test]
async fn a_measured_call_scales_the_prefix() {
    let (plain, provider) = after_a_turn(measured(0)).await;
    let req = &provider.requests()[0];
    let whole = estimate_request_tokens(&req.system, &req.messages, req.sent_tools());
    let (scaled, _) = after_a_turn(measured(2 * whole)).await;
    let (plain, scaled) = (
        plain.prefix_tokens().unwrap(),
        scaled.prefix_tokens().unwrap(),
    );
    assert_eq!(scaled.system, 2 * plain.system);
    assert_eq!(scaled.tools, 2 * plain.tools);
}
