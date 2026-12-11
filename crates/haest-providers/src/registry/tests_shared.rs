//! What every provider the registry builds gets from it: the dialect it
//! speaks, OpenRouter's routing and attribution, the headers and stall
//! timeouts, and the client.

use std::sync::Arc;

use serde_json::json;

use super::{
    tests::{entries, keys, over},
    *,
};
use crate::{
    driver_tests::Silent,
    routing::parse_routing,
    testing::{FakeHttp, FakeReply, collect, request},
};

#[tokio::test]
async fn openai_speaks_responses_while_openrouter_and_custom_servers_speak_chat_completions() {
    let t = FakeHttp::new(
        (0..3).map(|_| FakeReply::status(400, r#"{"error":{"message":"stop here"}}"#)),
    );
    let base = "http://localhost:1/v1";
    let custom = entries(json!({"local": {"type": "openai", "baseURL": base}}));
    let k = keys(&[
        ("OPENAI_API_KEY", "k"),
        ("OPENAI_BASE_URL", base),
        ("OPENROUTER_API_KEY", "k"),
        ("OPENROUTER_BASE_URL", base),
    ]);
    let reg = over(ProviderRegistry::new(k).with_custom(custom), &t);
    for spec in ["openai:gpt-5.5", "openrouter:openai/gpt-5.5", "local:qwen"] {
        let r = reg.resolve(spec).unwrap();
        collect(r.provider().stream(request(r.model()))).await;
    }
    let paths: Vec<String> = t.requests().into_iter().map(|r| r.url).collect();
    assert_eq!(
        paths,
        [
            "http://localhost:1/v1/responses",
            "http://localhost:1/v1/chat/completions",
            "http://localhost:1/v1/chat/completions"
        ]
    );
}

#[tokio::test]
async fn openrouter_routing_goes_out_only_when_handed_in_and_attribution_is_configurable() {
    let routing = json!({"global": {"banned": ["novita"], "favorites": []}}).to_string();
    let routing = parse_routing(&routing).unwrap();
    for handed in [None, routing] {
        let t = FakeHttp::new([FakeReply::status(400, "")]);
        let sends = handed.is_some();
        let reg = over(
            ProviderRegistry::new(keys(&[("OPENROUTER_API_KEY", "k")])),
            &t,
        )
        .with_app_url("https://example.test");
        let reg = match handed {
            Some(routing) => reg.with_routing(routing),
            None => reg,
        };
        let r = reg.resolve("openrouter:z-ai/glm-5").unwrap();
        collect(r.provider().stream(request(r.model()))).await;
        let sent = &t.requests()[0];
        assert_eq!(sent.json_body().get("provider").is_some(), sends);
        assert_eq!(sent.header("http-referer"), Some("https://example.test"));
        assert_eq!(sent.header("x-title"), Some("haest"));
    }
}

#[tokio::test]
async fn every_dialect_the_registry_builds_waits_only_the_headers_timeout_it_was_handed() {
    let silent = Arc::new(Silent::default());
    let keys = keys(&[
        ("ANTHROPIC_API_KEY", "k"),
        ("OPENAI_API_KEY", "k"),
        ("OPENROUTER_API_KEY", "k"),
    ]);
    let reg = ProviderRegistry::new(keys)
        .with_http(silent.clone())
        .with_retry(RetryPolicy::none())
        .with_headers_timeout(std::time::Duration::from_millis(20));
    for spec in ["anthropic:m", "openai:m", "openrouter:m"] {
        let r = reg.resolve(spec).unwrap();
        let ended = std::time::Duration::from_secs(5);
        let (_, msg) =
            tokio::time::timeout(ended, collect(r.provider().stream(request(r.model()))))
                .await
                .unwrap_or_else(|_| panic!("{spec} waited past its headers timeout"));
        assert_eq!(
            msg.stop_reason,
            haest_core::messages::StopReason::Error,
            "{spec}"
        );
    }
}

/// The registry hands its stall timeout to every dialect it builds.
#[tokio::test]
async fn every_dialect_the_registry_builds_ends_a_silent_stream_at_its_stall_timeout() {
    let opening = [
        (
            "anthropic:m",
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m\",\"usage\":{\"input_tokens\":1,\"output_tokens\":0}}}\n\n",
        ),
        (
            "openai:m",
            "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"r\"}}\n\n",
        ),
        (
            "openrouter:m",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\n\n",
        ),
    ];
    for (spec, first) in opening {
        let t = FakeHttp::new([FakeReply::sse(first).then(crate::testing::FakeEnd::Hang)]);
        let keys = keys(&[
            ("ANTHROPIC_API_KEY", "k"),
            ("OPENAI_API_KEY", "k"),
            ("OPENROUTER_API_KEY", "k"),
        ]);
        let reg = ProviderRegistry::new(keys)
            .with_http(t.clone())
            .with_retry(RetryPolicy::none())
            .with_stall_timeout(Some(std::time::Duration::from_millis(20)));
        let r = reg.resolve(spec).unwrap();
        let (_, msg) = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            collect(r.provider().stream(request(r.model()))),
        )
        .await
        .unwrap_or_else(|_| panic!("{spec} waited past its stall timeout"));
        assert_eq!(
            msg.stop_reason,
            haest_core::messages::StopReason::Error,
            "{spec}"
        );
    }
}

/// The client handed in stays the client whatever is set after it: the
/// requests go through it, never the shared default.
#[tokio::test]
async fn the_client_handed_in_survives_every_later_setter() {
    let t = FakeHttp::new([FakeReply::status(400, "")]);
    let reg = ProviderRegistry::new(keys(&[("OPENROUTER_API_KEY", "k")]))
        .with_http(t.clone())
        .with_retry(RetryPolicy::none())
        .with_headers_timeout(std::time::Duration::from_secs(5))
        .with_routing(RoutingScopes::default())
        .with_app_title("host")
        .with_app_url("https://host.test");
    let r = reg.resolve("openrouter:m").unwrap();
    collect(r.provider().stream(request(r.model()))).await;
    assert_eq!(t.requests().len(), 1, "sent through the fake");
    assert_eq!(t.requests()[0].header("x-title"), Some("host"));
}

/// Without reqwest there is no client to fall back on: a model call the host
/// handed no client ends as an error that says to hand one in, never a hang.
#[cfg(not(feature = "reqwest"))]
#[tokio::test]
async fn without_reqwest_a_registry_with_no_client_says_to_hand_one_in() {
    let reg = ProviderRegistry::new(keys(&[("OPENROUTER_API_KEY", "k")]));
    let r = reg.resolve("openrouter:m").unwrap();
    let (_, msg) = collect(r.provider().stream(request(r.model()))).await;
    assert_eq!(msg.stop_reason, haest_core::messages::StopReason::Error);
    let said = msg.error_message.unwrap_or_default();
    assert!(said.contains("hand one in"), "{said}");
}

/// The registry hands its output cap clamp to every dialect it builds, and
/// none has it unless asked.
#[tokio::test]
async fn every_dialect_the_registry_builds_clamps_only_when_told() {
    let afford =
        r#"{"error":{"message":"You requested up to 4096 tokens, but can only afford 100."}}"#;
    for spec in ["anthropic:m", "openai:m", "openrouter:m"] {
        for clamp in [false, true] {
            let t = FakeHttp::new([
                FakeReply::status(402, afford),
                FakeReply::status(402, afford),
            ]);
            let keys = keys(&[
                ("ANTHROPIC_API_KEY", "k"),
                ("OPENAI_API_KEY", "k"),
                ("OPENROUTER_API_KEY", "k"),
            ]);
            let mut reg = ProviderRegistry::new(keys)
                .with_http(t.clone())
                .with_retry(RetryPolicy::none());
            if clamp {
                reg = reg.with_max_tokens_clamp(true);
            }
            let r = reg.resolve(spec).unwrap();
            let req = request(r.model()).with_max_tokens(4096);
            let _ = collect(r.provider().stream(req)).await;
            assert_eq!(
                t.requests().len(),
                if clamp { 2 } else { 1 },
                "{spec} {clamp}"
            );
        }
    }
}
