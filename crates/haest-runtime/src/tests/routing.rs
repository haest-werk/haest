//! T143: every model request a conversation makes carries a routing key, so
//! a provider whose providers.json entry names a `sessionHeader` (opencode
//! go's `x-opencode-session`, which refuses a request without it) gets the
//! header from main and from each subagent alike, and OpenRouter its
//! `session_id`. A subagent's key is its own (the session id, then its name),
//! so its prompt cache routes with itself, not with main's. Claude Code's
//! session header on a Claude.ai subscription names the conversation
//! instead: main's session id for every agent. Only the HTTP client is a
//! fake: the provider, the hub and the Agent tool are the real ones.

use std::{collections::HashMap, sync::Arc};

use haest_core::{LoopEvent, fs::MemFs};
use haest_providers::{
    CustomProviderConfig, CustomProviders,
    testing::{FakeHttp, FakeReply, chat_sse, typed_sse},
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

/// The Chat Completions turn: main delegates; the subagent answers (and
/// its quiet nudge); main answers (and its quiet nudge). Spare replies
/// answer any other call.
fn chat_turn() -> Vec<FakeReply> {
    [delegates()]
        .into_iter()
        .chain((0..6).map(|_| answered()))
        .collect()
}

/// One Messages API answer of one content block, `block` then `delta`.
fn claude_answer(block: Value, delta: Value, stop: &str) -> FakeReply {
    FakeReply::sse(typed_sse(&[
        json!({"type": "message_start", "message": {"model": "claude", "usage": {"input_tokens": 10}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": block}),
        json!({"type": "content_block_delta", "index": 0, "delta": delta}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": stop}, "usage": {"output_tokens": 1}}),
        json!({"type": "message_stop"}),
    ]))
}

/// [`chat_turn`] on the Messages API.
fn claude_turn() -> Vec<FakeReply> {
    let call = json!({"type": "tool_use", "id": "toolu_1", "name": "Agent", "input": {}});
    let input = json!({"description": "helper", "prompt": "do the work"}).to_string();
    let input = json!({"type": "input_json_delta", "partial_json": input});
    let text = || {
        let delta = json!({"type": "text_delta", "text": "done"});
        claude_answer(json!({"type": "text", "text": ""}), delta, "end_turn")
    };
    [claude_answer(call, input, "tool_use")]
        .into_iter()
        .chain((0..6).map(|_| text()))
        .collect()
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

/// One human turn on `inputs`, answered by `replies` ([`chat_turn`]), in
/// which main starts one foreground subagent: the session id and the HTTP
/// client every request went to.
async fn delegated(inputs: RuntimeInputs, replies: Vec<FakeReply>) -> (String, FakeHttp) {
    let http = FakeHttp::new(replies);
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

/// The name the one subagent `delegated` starts gets: its description's.
const SUB: &str = "helper-1";

/// `sent`, each request's routing key in order, is main's under `session`
/// and the subagent's under its own, `<session>/<its name>`: a name, not
/// a per-process id, so it routes the same after a restart.
fn routes_apart(session: &str, sent: &[Option<String>]) {
    // Main's first request delegates; the foreground subagent's come next.
    assert_eq!(sent[0].as_deref(), Some(session), "{sent:?}");
    let sub = format!("{session}/{SUB}");
    assert_eq!(sent[1].as_ref(), Some(&sub), "{sent:?}");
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
    let (session, http) = delegated(inputs("go:m").with_providers(go()), chat_turn()).await;
    let sent: Vec<_> = (http.requests().iter())
        .map(|req| req.header(HEADER).map(str::to_string))
        .collect();
    routes_apart(&session, &sent);
}

/// On a Claude.ai subscription, Claude Code's session header names the
/// conversation: every request, the subagent's too, sends main's session
/// id, a UUID, never a subagent's own routing key. The subagent names
/// itself in `x-claude-code-agent-id`, main in none, as Claude Code does.
#[tokio::test]
async fn a_subagents_claude_subscription_requests_send_mains_session_id() {
    let keys = HashMap::from([("CLAUDE_CODE_OAUTH_TOKEN".to_string(), "t".to_string())]);
    let inputs = inputs("anthropic:claude-haiku-5-5").with_keys(keys);
    let (session, http) = delegated(inputs, claude_turn()).await;
    uuid::Uuid::parse_str(&session).expect("the session id is a UUID");
    let sent: Vec<_> = (http.requests().iter())
        .map(|req| {
            let header = |name| req.header(name).map(str::to_string);
            (
                header("x-claude-code-session-id"),
                header("x-claude-code-agent-id"),
            )
        })
        .collect();
    // Main's request, then the foreground subagent's, then main's again.
    assert!(sent.len() > 2, "{sent:?}");
    assert!(
        sent.iter()
            .all(|(s, _)| s.as_deref() == Some(session.as_str())),
        "{session}: {sent:?}"
    );
    assert_eq!(sent[0].1, None, "main names no agent: {sent:?}");
    assert_eq!(sent[1].1.as_deref(), Some(SUB), "{sent:?}");
    assert_eq!(sent.last().and_then(|(_, a)| a.clone()), None, "{sent:?}");
}

/// OpenRouter's sticky routing (`session_id`) keeps a subagent's requests
/// on the provider holding its own cache, apart from main's.
#[tokio::test]
async fn a_subagents_openrouter_requests_carry_a_session_id_of_its_own() {
    let keys = HashMap::from([("OPENROUTER_API_KEY".to_string(), "k".to_string())]);
    let inputs = inputs("openrouter:vendor/m").with_keys(keys);
    let (session, http) = delegated(inputs, chat_turn()).await;
    let sent: Vec<_> = (http.requests().iter())
        .map(|req| req.json_body()["session_id"].as_str().map(str::to_string))
        .collect();
    routes_apart(&session, &sent);
}
