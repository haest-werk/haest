//! A `"type": "openai-responses"` entry: the Responses API at the entry's
//! server, with the entry's key, headers and session header.

use haest_core::messages::{Message, TextPhase};
use serde_json::json;

use super::{
    tests::{entries, keys, over},
    *,
};
use crate::testing::{FakeHttp, FakeReply, collect, request_with, typed_sse};

/// What an OpenCode Go entry for a Muse model looks like.
fn go_entry() -> serde_json::Value {
    json!({"go": {"type": "openai-responses", "baseURL": "https://opencode.ai/inference/go/openai/v1",
        "apiKeyEnv": "GO_KEY", "headers": {"User-Agent": "haest-test"}}})
}

#[test]
fn the_type_openai_responses_reads_as_the_responses_dialect() {
    let entry = CustomProviderConfig::from_json(&go_entry()["go"]).unwrap();
    assert_eq!(entry.dialect, Dialect::OpenAiResponses);
    assert_eq!(entry.dialect.as_str(), "openai-responses");
    let built =
        CustomProviderConfig::openai_responses("https://opencode.ai/inference/go/openai/v1");
    assert_eq!(built.dialect, Dialect::OpenAiResponses);
    assert_eq!(built.base_url, entry.base_url);
}

/// The entry speaks the Responses API to its own server: `<baseURL>/responses`,
/// its key as a bearer token, its headers, and under `opencode.ai` the
/// session header the gateway requires. A commentary note it streams comes
/// back with its phase.
#[tokio::test]
async fn an_openai_responses_entry_posts_to_its_server_and_keeps_the_phase() {
    let events = [
        json!({"type": "response.output_item.added", "output_index": 0,
            "item": {"type": "message", "role": "assistant", "phase": "commentary", "content": []}}),
        json!({"type": "response.output_text.delta", "output_index": 0, "delta": "Looking."}),
        json!({"type": "response.output_item.done", "output_index": 0,
            "item": {"type": "message", "role": "assistant", "phase": "commentary",
                "content": [{"type": "output_text", "text": "Looking."}]}}),
        json!({"type": "response.completed", "response": {"usage": {"input_tokens": 1, "output_tokens": 1}}}),
    ];
    let t = FakeHttp::new([FakeReply::sse(typed_sse(&events))]);
    let reg = over(
        ProviderRegistry::new(keys(&[("GO_KEY", "go-key")])).with_custom(entries(go_entry())),
        &t,
    );
    let r = reg.resolve("go:muse-ember-1.1-free").unwrap();
    assert_eq!(r.provider().id(), "go");
    let req = request_with(r.model(), vec![Message::user("hi")]).with_routing_key("session-1");
    let (_, answer) = collect(r.provider().stream(req)).await;

    let sent = &t.requests()[0];
    assert_eq!(
        sent.url,
        "https://opencode.ai/inference/go/openai/v1/responses"
    );
    assert_eq!(sent.header("authorization"), Some("Bearer go-key"));
    assert_eq!(sent.header("user-agent"), Some("haest-test"));
    assert_eq!(sent.header("x-opencode-session"), Some("session-1"));
    assert_eq!(t.last_body()["model"], "muse-ember-1.1-free");
    assert_eq!(t.last_body()["input"][0]["role"], "user");

    let phase = answer.content.iter().find_map(|p| match p {
        haest_core::AssistantPart::Text { phase, .. } => Some(*phase),
        _ => None,
    });
    assert_eq!(phase, Some(Some(TextPhase::Commentary)));
    assert!(answer.is_commentary_only());
}
