//! The model's thinking text, asked for only when the request says so
//! (`thinking_display`), and the refusal an organization that is not
//! verified gets when it is (bug B3).

use haest_core::{
    messages::StopReason,
    provider::{Effort, ThinkingDisplay},
    remedy::{Limit, Remedies},
};
use serde_json::{Value, json};

use super::*;
use crate::testing::{FakeHttp, FakeReply, collect, request};

fn body(req: &ProviderRequest) -> Value {
    build_responses_body(&ResponsesOptions::new("openai", "k"), req)
}

fn summarized(effort: Effort) -> ProviderRequest {
    request("gpt-5.5")
        .with_effort(effort)
        .with_thinking_display(ThinkingDisplay::Summarized)
}

/// B3: OpenAI refuses `reasoning.summary` (400, `unsupported_value`) for an
/// organization that is not verified, so a request that did not ask for the
/// thinking text must not carry it, or every call with an effort fails.
#[test]
fn a_default_request_asks_for_no_reasoning_summary() {
    let reasoning = &body(&request("gpt-5.5").with_effort(Effort::High))["reasoning"];
    assert_eq!(reasoning["effort"], json!("high"));
    assert!(reasoning.get("summary").is_none(), "{reasoning}");
}

#[test]
fn summarized_asks_for_the_reasoning_summary() {
    let reasoning = &body(&summarized(Effort::High))["reasoning"];
    assert_eq!(reasoning["effort"], json!("high"));
    assert_eq!(reasoning["summary"], json!("auto"));
}

/// `off` asks for no reasoning, so there is nothing to summarize: asking
/// anyway would fail an unverified organization for nothing.
#[test]
fn reasoning_off_asks_for_no_summary() {
    let reasoning = &body(&summarized(Effort::Off))["reasoning"];
    assert_eq!(reasoning["effort"], json!("none"));
    assert!(reasoning.get("summary").is_none(), "{reasoning}");
}

/// OpenAI's refusal of a summary for an organization it has not verified.
fn refusal(param: &str, code: &str) -> FakeReply {
    let error = json!({"error": {
        "message": "Your organization must be verified to generate reasoning summaries.",
        "type": "invalid_request_error", "param": param, "code": code,
    }});
    FakeReply::status(400, error.to_string())
}

/// The host's remedy for [`Limit::ThinkingSummary`], and none for any other.
fn host_remedy() -> Remedies {
    Remedies::new(|limit| (limit == Limit::ThinkingSummary).then(|| "HOST-REMEDY".to_string()))
}

/// What `req` failed with, refused with `reply`.
async fn refused(req: ProviderRequest, reply: FakeReply) -> String {
    let http = FakeHttp::new([reply]);
    let provider = ResponsesProvider::new(ResponsesOptions::new("openai", "k"), http)
        .with_remedies(host_remedy());
    let (_, msg) = collect(provider.stream(req)).await;
    assert_eq!(msg.stop_reason, StopReason::Error);
    msg.error_message.unwrap_or_default()
}

async fn refused_with(reply: FakeReply) -> String {
    refused(summarized(Effort::High), reply).await
}

/// The host's way to stop asking (its setting) follows OpenAI's message.
#[tokio::test]
async fn a_refused_summary_carries_the_hosts_remedy() {
    let error = refused_with(refusal("reasoning.summary", "unsupported_value")).await;
    assert!(error.contains("organization must be verified"), "{error}");
    assert!(error.contains("HOST-REMEDY"), "{error}");
}

/// A request that asked for no summary is not told to stop asking for one
/// (it already does): the remedy follows only a refusal of the summary
/// that request asked for.
#[tokio::test]
async fn a_request_that_asked_for_no_summary_gets_no_remedy() {
    for req in [
        request("gpt-5.5").with_effort(Effort::High),
        summarized(Effort::Off),
    ] {
        let error = refused(req, refusal("reasoning.summary", "unsupported_value")).await;
        assert!(error.contains("organization must be verified"), "{error}");
        assert!(!error.contains("HOST-REMEDY"), "{error}");
    }
}

/// The registry hands its remedies to the `openai` provider it builds.
#[tokio::test]
async fn the_registrys_openai_provider_adds_the_hosts_remedy() {
    let http = FakeHttp::new([refusal("reasoning.summary", "unsupported_value")]);
    let keys = |name: &str| (name == "OPENAI_API_KEY").then(|| "k".to_string());
    let registry = crate::ProviderRegistry::new(keys)
        .with_http(http)
        .with_remedies(host_remedy());
    let openai = registry.resolve("openai:gpt-5.5").unwrap();
    let (_, msg) = collect(openai.provider().stream(summarized(Effort::High))).await;
    let error = msg.error_message.unwrap_or_default();
    assert!(error.contains("HOST-REMEDY"), "{error}");
}

/// Any other refusal is OpenAI's message alone.
#[tokio::test]
async fn another_refusal_gets_no_remedy() {
    for (param, code) in [
        ("reasoning.effort", "unsupported_value"),
        ("reasoning.summary", "invalid_type"),
    ] {
        let error = refused_with(refusal(param, code)).await;
        assert!(error.contains("organization must be verified"), "{error}");
        assert!(!error.contains("HOST-REMEDY"), "{error}");
    }
}
