//! `effort = off` over the wire on OpenAI's own API: a model whose reasoning
//! is mandatory is never sent `none` (a 400 every turn), so its catalog row
//! must say `mandatory` and the loop sends the cheapest level the row lists.
//! A row with no `reasoning` block is a model that may stop thinking.

use haest_core::{LiveTools, Tools, provider::Effort};
use serde_json::Value;

use crate::{
    side_question_tests::{agent_at, turn},
    testing::{FakeHttp, ok_reply as ok},
};

/// The `reasoning.effort` the first request to `spec` carried at `effort`.
async fn sent_effort(spec: &str, effort: Effort) -> Option<String> {
    let http = FakeHttp::new([ok(spec)]);
    let live = LiveTools::from(Tools::new());
    let mut agent = agent_at(&http, spec, &live, effort);
    turn(&mut agent, "hi").await;
    let body = http.requests()[0].json_body();
    let sent = body.pointer("/reasoning/effort").and_then(Value::as_str);
    sent.map(str::to_string)
}

/// Every direct OpenAI row whose model reasons mandatorily (OpenRouter's
/// `/api/v1/models` says so for each, 2026-12-12, and haest's OpenRouter
/// rows of the same models agree where they exist).
#[tokio::test]
async fn off_on_a_direct_openai_model_that_must_reason_sends_its_cheapest_level_not_none() {
    let specs = [
        "openai:gpt-6.3-astra",
        "openai:gpt-6.2-sol",
        "openai:gpt-6.1-sol",
    ];
    let mut sent = Vec::new();
    for spec in specs {
        sent.push((spec, sent_effort(spec, Effort::Off).await));
    }
    let want = specs.map(|spec| (spec, Some("low".to_string())));
    assert_eq!(sent, want);
}

/// The other side: Luna may stop thinking, so `off` is still `none`.
#[tokio::test]
async fn off_on_a_direct_openai_model_that_may_stop_thinking_is_still_none() {
    let sent = sent_effort("openai:gpt-6-luna", Effort::Off).await;
    assert_eq!(sent.as_deref(), Some("none"));
}
