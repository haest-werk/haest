//! A key the host renews reaches the next request.

use std::sync::{Arc, Mutex};

use haest_core::KeySource;
use serde_json::json;

use super::{tests::over, *};
use crate::testing::{FakeHttp, FakeReply, collect, request, typed_sse};

/// A host whose key changes when the test says, as a renewed key does.
struct Renewing(Arc<Mutex<String>>);

impl KeySource for Renewing {
    fn key(&self, name: &str) -> Option<String> {
        (name == "ANTHROPIC_API_KEY").then(|| self.0.lock().unwrap().clone())
    }
}

fn hi() -> FakeReply {
    FakeReply::sse(typed_sse(&[
        json!({"type": "message_start", "message": {"model": "claude", "usage": {}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": "hi"}}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 1}}),
    ]))
}

/// The loop resolves the model before every call: a provider whose key
/// changed is built again with the new one, and one whose key did not is
/// the same provider as before.
#[tokio::test]
async fn a_renewed_key_reaches_the_next_request_and_an_unchanged_one_keeps_the_provider() {
    const SPEC: &str = "anthropic:claude-haiku-5-5";
    let key = Arc::new(Mutex::new("sk-first".to_string()));
    let t = FakeHttp::new([hi(), hi()]);
    let reg = over(ProviderRegistry::new(Renewing(Arc::clone(&key))), &t);

    let first = reg.resolve(SPEC).unwrap();
    let again = reg.resolve(SPEC).unwrap();
    assert!(ProviderRef::ptr_eq(first.provider(), again.provider()));
    collect(first.provider().stream(request(first.model()))).await;

    *key.lock().unwrap() = "sk-renewed".into();
    let renewed = reg.resolve(SPEC).unwrap();
    assert!(!ProviderRef::ptr_eq(first.provider(), renewed.provider()));
    collect(renewed.provider().stream(request(renewed.model()))).await;

    let sent: Vec<Option<String>> = (t.requests().iter())
        .map(|r| r.header("x-api-key").map(str::to_string))
        .collect();
    assert_eq!(sent, [Some("sk-first".into()), Some("sk-renewed".into())]);
}
