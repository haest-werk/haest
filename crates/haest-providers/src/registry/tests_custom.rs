//! What a custom provider sends, and how a providers.json entry reads.

use std::path::Path;

use haest_core::{fs::MemFs, messages::Message};
use serde_json::json;

use super::{
    tests::{entries, keys, over, registry},
    *,
};
use crate::testing::{FakeHttp, FakeReply, collect, request, request_with, typed_sse};

#[tokio::test]
async fn custom_providers_come_from_providers_json_by_dialect() {
    let file = json!({
        "local": {"type": "openai", "baseURL": "http://localhost:1234/v1", "apiKeyEnv": "LOCAL_KEY"},
        "proxy": {"type": "anthropic", "baseURL": "http://proxy", "apiKey": "x"},
    });
    let fs = MemFs::from_files([("/cfg/providers.json", file.to_string())]);
    let custom = load_custom_providers(&fs, Path::new("/cfg")).await.unwrap();
    let reg = registry(keys(&[]), custom);
    assert_eq!(reg.resolve("local:qwen").unwrap().provider().id(), "local");
    assert_eq!(
        reg.resolve("proxy:claude").unwrap().provider().id(),
        "proxy"
    );
    assert!(reg.names().contains(&"local".to_string()));
}

/// A local server takes any key, so an entry with no key sends a
/// placeholder; but an `apiKeyEnv` whose source is set and failed (its
/// command) is a provider that cannot be used, not one sent a placeholder
/// that the gateway then refuses with a bare 401.
#[test]
fn an_api_key_env_the_host_could_not_read_makes_the_entry_unavailable() {
    struct Failed;
    impl haest_core::KeySource for Failed {
        fn key(&self, _: &str) -> Option<String> {
            None
        }
        fn why_none(&self, name: &str) -> Option<String> {
            (name == "GATEWAY_KEY").then(|| "GATEWAY_KEY_COMMAND: exit 1".to_string())
        }
    }
    let custom = entries(json!({
        "gateway": {"type": "openai", "baseURL": "http://gw/v1", "apiKeyEnv": "GATEWAY_KEY"},
        "local": {"type": "openai", "baseURL": "http://localhost:1234/v1", "apiKeyEnv": "LOCAL_KEY"},
    }));
    let reg = registry(Failed, custom);
    match reg.resolve("gateway:m") {
        Err(ModelError::Unavailable { provider, source }) => {
            assert_eq!(provider, "gateway");
            assert!(source.to_string().contains("exit 1"), "{source}");
        }
        other => panic!("{other:?}"),
    }
    // No reason: no key at all, and the placeholder goes as before.
    assert_eq!(reg.resolve("local:m").unwrap().provider().id(), "local");
}

/// Anthropic signs thinking per endpoint: a gateway's signature sent to
/// Anthropic itself (or the other way round) is a refused request.
#[tokio::test]
async fn a_custom_anthropic_entry_is_its_own_provider_and_its_thinking_replays_only_to_itself() {
    let signed = typed_sse(&[
        json!({"type": "message_start", "message": {"model": "claude", "usage": {}}}),
        json!({"type": "content_block_start", "index": 0,
               "content_block": {"type": "thinking", "thinking": "hmm", "signature": "gateway-sig"}}),
        json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": "hi"}}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 1}}),
    ]);
    let t = FakeHttp::new([
        FakeReply::sse(signed),
        FakeReply::status(400, ""),
        FakeReply::status(400, ""),
    ]);
    let custom = entries(json!({"gateway": {"type": "anthropic", "baseURL": "http://gateway"}}));
    let reg = over(
        ProviderRegistry::new(keys(&[("ANTHROPIC_API_KEY", "k")])).with_custom(custom),
        &t,
    );
    let gateway = reg.resolve("gateway:claude").unwrap();
    assert_eq!(gateway.provider().id(), "gateway");
    let (_, answer) = collect(gateway.provider().stream(request(gateway.model()))).await;
    assert_eq!(answer.provider, "gateway");

    let history = vec![
        Message::user("hi"),
        Message::Assistant(answer),
        Message::user("again"),
    ];
    for spec in ["gateway:claude", "anthropic:claude"] {
        let r = reg.resolve(spec).unwrap();
        collect(
            r.provider()
                .stream(request_with(r.model(), history.clone())),
        )
        .await;
    }
    let replays_thinking = |i: usize| {
        let body = t.requests()[i].json_body();
        body["messages"][1]["content"]
            .as_array()
            .unwrap()
            .iter()
            .any(|block| block["type"] == "thinking")
    };
    assert!(replays_thinking(1), "to the gateway that signed it");
    assert!(!replays_thinking(2), "never to Anthropic itself");
}

/// D81: a strict Anthropic-compatible server refuses a field it does not
/// know (`thinking.display: Extra inputs are not permitted`), so a default
/// request, thinking included, carries no `display`: the setting that would
/// turn it off cannot be the thing that breaks the gateway.
#[tokio::test]
async fn a_default_request_to_a_custom_anthropic_server_sends_no_display() {
    let t = FakeHttp::new([FakeReply::status(400, "")]);
    let custom = entries(json!({"gateway": {"type": "anthropic", "baseURL": "http://gateway"}}));
    let reg = over(ProviderRegistry::new(keys(&[])).with_custom(custom), &t);
    let r = reg.resolve("gateway:claude-opus-5-5").unwrap();
    let req = request(r.model()).with_effort(haest_core::provider::Effort::High);
    collect(r.provider().stream(req)).await;
    let thinking = &t.requests()[0].json_body()["thinking"];
    assert_eq!(thinking["type"], json!("adaptive"), "{thinking}");
    assert!(thinking.get("display").is_none(), "{thinking}");
}

/// A configured header replaces a default of the same name, whatever its case:
/// a proxy that takes its key in `x-api-key` gets that one only.
#[tokio::test]
async fn a_configured_header_replaces_the_anthropic_default_of_that_name() {
    let t = FakeHttp::new([FakeReply::status(400, "")]);
    let custom = entries(
        json!({"proxy": {"type": "anthropic", "baseURL": "http://proxy",
        "headers": {"X-Api-Key": "tok", "Accept": "text/event-stream"}}}),
    );
    let reg = over(ProviderRegistry::new(keys(&[])).with_custom(custom), &t);
    let r = reg.resolve("proxy:claude").unwrap();
    collect(r.provider().stream(request(r.model()))).await;
    let sent = &t.requests()[0].headers;
    let values = |name: &str| -> Vec<&str> {
        sent.iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .collect()
    };
    assert_eq!(values("x-api-key"), ["tok"]);
    assert_eq!(values("accept"), ["text/event-stream"]);
    assert_eq!(values("anthropic-version").len(), 1);
}

#[test]
fn the_key_and_header_values_never_show_in_debug_output() {
    let entry = json!({
        "baseURL": "http://user:URL-SECRET@localhost:1234/v1",
        "apiKey": "sk-SECRET",
        "apiKeyEnv": "LOCAL_KEY",
        "headers": {"x-proxy-key": "HEADER-SECRET"}
    });
    let cfg = CustomProviderConfig::from_json(&entry).unwrap();
    let shown = format!("{cfg:?}");
    assert!(!shown.contains("SECRET"), "{shown}");
    assert!(
        shown.contains("LOCAL_KEY") && shown.contains("x-proxy-key"),
        "{shown}"
    );
    let entries = entries(json!({"local": entry}));
    assert_eq!(format!("{entries:?}"), r#"CustomProviders(["local"])"#);
}

/// The key an entry sends: its own, else the host's under `apiKeyEnv`, else
/// none, and then the provider sends a placeholder a local server takes.
#[tokio::test]
async fn an_entry_without_a_key_has_none_and_its_provider_sends_a_placeholder() {
    let host = keys(&[("LOCAL_KEY", "from-host")]);
    let own = CustomProviderConfig {
        api_key: Some("own".into()),
        api_key_env: Some("LOCAL_KEY".into()),
        ..CustomProviderConfig::default()
    };
    assert_eq!(own.key(host.as_ref()).as_deref(), Some("own"));
    let named = CustomProviderConfig {
        api_key_env: Some("LOCAL_KEY".into()),
        ..CustomProviderConfig::default()
    };
    assert_eq!(named.key(host.as_ref()).as_deref(), Some("from-host"));
    let bare = CustomProviderConfig::openai("http://localhost:1/v1");
    assert_eq!(bare.key(host.as_ref()), None);

    let t = FakeHttp::new([FakeReply::status(400, "")]);
    let reg = over(
        ProviderRegistry::new(host).with_custom_provider("local", bare),
        &t,
    );
    let r = reg.resolve("local:m").unwrap();
    collect(r.provider().stream(request(r.model()))).await;
    let sent = &t.requests()[0].headers;
    assert!(
        sent.contains(&("authorization".to_string(), "Bearer none".to_string())),
        "{sent:?}"
    );
}

/// A gateway that routes by a session header gets the conversation's session
/// id in the header the entry names, and a server under `opencode.ai` gets
/// `x-opencode-session` without naming it.
#[tokio::test]
async fn an_entry_sends_the_session_id_in_the_header_it_names() {
    let t = FakeHttp::new([
        FakeReply::status(400, ""),
        FakeReply::status(400, ""),
        FakeReply::status(400, ""),
        FakeReply::status(400, ""),
    ]);
    let custom = entries(json!({
        "routed": {"type": "openai", "baseURL": "http://routed/v1", "sessionHeader": "x-session"},
        "go": {"type": "anthropic", "baseURL": "https://opencode.ai/inference/go/anthropic"},
        "plain": {"type": "openai", "baseURL": "http://plain/v1"},
    }));
    let reg = over(ProviderRegistry::new(keys(&[])).with_custom(custom), &t);

    let mut sent = Vec::new();
    for (spec, routing) in [
        ("routed:m", Some("session-1")),
        ("go:claude", Some("session-1")),
        ("plain:m", Some("session-1")),
        ("routed:m", None),
    ] {
        let r = reg.resolve(spec).unwrap();
        let req = match routing {
            Some(key) => request(r.model()).with_routing_key(key),
            None => request(r.model()),
        };
        collect(r.provider().stream(req)).await;
        sent.push(t.requests().last().unwrap().headers.clone());
    }
    let value = |headers: &[(String, String)], name: &str| -> Option<String> {
        headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    };

    assert_eq!(value(&sent[0], "x-session").as_deref(), Some("session-1"));
    assert_eq!(value(&sent[0], "x-opencode-session"), None);
    assert_eq!(
        value(&sent[1], "x-opencode-session").as_deref(),
        Some("session-1")
    );
    assert_eq!(value(&sent[2], "x-session"), None);
    assert_eq!(value(&sent[2], "x-opencode-session"), None);
    assert_eq!(value(&sent[3], "x-session"), None, "no key, no header");
}

/// The session header goes on last: it replaces a static header of the same
/// name, whatever its case.
#[tokio::test]
async fn the_session_header_replaces_a_static_one_of_the_same_name() {
    let t = FakeHttp::new([FakeReply::status(400, "")]);
    let custom = entries(
        json!({"routed": {"type": "openai", "baseURL": "http://routed/v1",
        "sessionHeader": "x-session", "headers": {"X-Session": "stale"}}}),
    );
    let reg = over(ProviderRegistry::new(keys(&[])).with_custom(custom), &t);
    let r = reg.resolve("routed:m").unwrap();
    collect(
        r.provider()
            .stream(request(r.model()).with_routing_key("session-1")),
    )
    .await;
    let sent = &t.requests()[0].headers;
    let values: Vec<&str> = sent
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("x-session"))
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!(values, ["session-1"]);
}

#[test]
fn a_session_header_that_is_not_a_string_is_refused() {
    let bad = json!({"baseURL": "http://gw/v1", "sessionHeader": 3});
    assert!(matches!(
        CustomProviderConfig::from_json(&bad),
        Err(EntryProblem::NotAString {
            key: "sessionHeader",
            ..
        })
    ));
}

/// An entry deserializes as `from_json` reads it, and a host's typed entry
/// is the same entry as the file's.
#[test]
fn an_entry_deserializes_as_from_json_reads_it() {
    let raw = json!({"type": "anthropic", "baseURL": "https://gw", "apiKeyEnv": "GW"});
    let read: CustomProviderConfig = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(read, CustomProviderConfig::from_json(&raw).unwrap());
    assert_eq!(
        read,
        CustomProviderConfig {
            api_key_env: Some("GW".into()),
            ..CustomProviderConfig::anthropic("https://gw")
        }
    );
    let typo = serde_json::from_value::<CustomProviderConfig>(json!({"type": "anthropc"}));
    assert!(typo.unwrap_err().to_string().contains("anthropc"));
    let file = entries(json!({"gw": raw}));
    assert_eq!(file.get("gw").unwrap().unwrap(), read);
}
