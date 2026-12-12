//! T143: every model request a conversation makes carries a routing key, so
//! a provider whose providers.json entry names a `sessionHeader` (opencode
//! go's `x-opencode-session`, which refuses a request without it) gets the
//! header from main and from each subagent alike, and OpenRouter its
//! `session_id`. A subagent's key is its
//! own (the session id, then its id), so its prompt cache routes with
//! itself, not with main's. Only the HTTP client is a fake: the provider,
//! the hub and the Agent tool are the real ones.

use std::{collections::HashMap, sync::Arc};

use haest_core::{LoopEvent, fs::MemFs};
use haest_providers::{
    CustomProviderConfig, CustomProviders,
    testing::{FakeHttp, FakeReply, chat_sse},
};
use haest_settings::Settings;
use serde_json::{Value, json};

use super::hardcoded;
use crate::{
    BuildOptions, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

const HEADER: &str = "x-opencode-session";

/// One Chat Completions chunk with `delta`, ending the choice with `reason`.
fn chunk(delta: Value, reason: Option<&str>) -> Value {
    json!({
        "id": "c", "object": "chat.completion.chunk", "created": 0, "model": "m",
        "choices": [{"index": 0, "delta": delta, "finish_reason": reason}],
    })
}

/// A text answer "done".
fn answered() -> FakeReply {
    FakeReply::sse(chat_sse(&[chunk(json!({"content": "done"}), Some("stop"))]))
}

/// Main's answer that starts one subagent in the foreground.
fn delegates() -> FakeReply {
    let input = json!({"description": "helper", "prompt": "do the work"}).to_string();
    let call = json!({"tool_calls": [{"index": 0, "id": "call_1", "type": "function",
        "function": {"name": "Agent", "arguments": input}}]});
    FakeReply::sse(chat_sse(&[chunk(call, Some("tool_calls"))]))
}

/// providers.json's `go`: a Chat Completions gateway that routes by the
/// session header.
fn go() -> CustomProviders {
    CustomProviders::new().with_entry(
        "go",
        CustomProviderConfig::openai("http://go.example/v1")
            .with_api_key("k")
            .with_session_header(HEADER),
    )
}

/// The value of `name` in `headers`, whatever its case.
fn header(headers: &[(String, String)], name: &str) -> Option<String> {
    (headers.iter())
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
}

/// One human turn on `inputs` in which main starts one foreground
/// subagent: the session id and the HTTP client every request went to.
/// Main delegates; the subagent answers (and its quiet nudge); main
/// answers (and its quiet nudge). Spare replies answer any other call.
async fn delegated(inputs: RuntimeInputs) -> (String, FakeHttp) {
    let http = FakeHttp::new([delegates()].into_iter().chain((0..6).map(|_| answered())));
    let inputs = inputs.with_http(http.clone());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    let outcome = rt.human_turn("delegate it", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    (rt.session_id(), http)
}

/// Settings with subagents on, on `model_spec`.
fn inputs(model_spec: &str) -> RuntimeInputs {
    let settings = Settings {
        model_spec: model_spec.into(),
        agents: true,
        ..hardcoded()
    };
    RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
}

/// `sent`, each request's routing key in order, is main's under `session`
/// and the subagent's under a key of its own derived from it.
fn routes_apart(session: &str, sent: &[Option<String>]) {
    // Main's first request delegates; the foreground subagent's come next.
    assert_eq!(sent[0].as_deref(), Some(session), "{sent:?}");
    let sub = sent[1]
        .clone()
        .expect("the subagent's first request carries its key");
    assert!(
        sub.starts_with(&format!("{session}/")) && sub.len() > session.len() + 1,
        "the subagent routes by its own key, derived from {session}: {sub}"
    );
    // Every request is main's or the subagent's, under its own key, and
    // main went on after the subagent answered.
    let mains = sent.iter().filter(|k| k.as_deref() == Some(session));
    let subs = sent.iter().filter(|k| k.as_ref() == Some(&sub));
    assert_eq!(mains.count() + subs.count(), sent.len(), "{sent:?}");
    assert_eq!(
        sent.last().cloned().flatten().as_deref(),
        Some(session),
        "{sent:?}"
    );
}

#[tokio::test]
async fn a_subagents_requests_carry_the_session_header_with_its_own_key() {
    let (session, http) = delegated(inputs("go:m").with_providers(go())).await;
    let sent: Vec<_> = (http.requests().iter())
        .map(|req| header(&req.headers, HEADER))
        .collect();
    routes_apart(&session, &sent);
}

/// OpenRouter's sticky routing (`session_id`) keeps a subagent's requests
/// on the provider holding its own cache, apart from main's.
#[tokio::test]
async fn a_subagents_openrouter_requests_carry_a_session_id_of_its_own() {
    let keys = HashMap::from([("OPENROUTER_API_KEY".to_string(), "k".to_string())]);
    let (session, http) = delegated(inputs("openrouter:vendor/m").with_keys(keys)).await;
    let sent: Vec<_> = (http.requests().iter())
        .map(|req| req.json_body()["session_id"].as_str().map(str::to_string))
        .collect();
    routes_apart(&session, &sent);
}
