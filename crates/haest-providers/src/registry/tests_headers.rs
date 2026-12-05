//! The headers a custom provider sends: its own, the session header, and
//! the names an entry may set.

use serde_json::json;

use super::{
    tests::{entries, keys, over},
    *,
};
use crate::testing::{FakeHttp, FakeReply, collect, request};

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
