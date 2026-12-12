//! The headers a custom provider sends: its own, the session header, and
//! the names and values an entry may set.

use haest_http::__private::HeaderRefused;
use serde_json::json;

use super::{
    error::Refused,
    tests::{AskedKeys, entries, keys, over, registry},
    *,
};
use crate::testing::{FakeHttp, FakeReply, collect, request};

/// What `spec`'s resolve was refused with as a header an entry sets: where
/// it was set, and the header; None when it was not.
fn refused_header(reg: &ProviderRegistry, spec: &str) -> Option<(SetBy, HeaderRefused)> {
    let Err(ModelError::Unavailable { source, .. }) = reg.resolve(spec) else {
        return None;
    };
    let refused = source.downcast_ref::<Refused<HeaderRefused>>()?;
    Some((refused.from, refused.source.clone()))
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

/// T143: a gateway's session header routes each agent, so a subagent's
/// request sends its own key there (`<routing key>/<agent>`), and none of
/// Claude Code's headers: on every dialect, whether the entry names the
/// header or an `opencode.ai` URL brings it.
#[tokio::test]
async fn a_gateways_session_header_carries_a_subagents_own_key() {
    let t = FakeHttp::new((0..4).map(|_| FakeReply::status(400, "")));
    let custom = entries(json!({
        "go-claude": {"type": "anthropic", "baseURL": "https://opencode.ai/inference/go/anthropic"},
        "go-muse": {"type": "openai-responses", "baseURL": "https://opencode.ai/inference/go/openai/v1"},
        "named-responses": {"type": "openai-responses", "baseURL": "http://routed/v1", "sessionHeader": "x-opencode-session"},
        "named-chat": {"type": "openai", "baseURL": "http://routed/v1", "sessionHeader": "x-opencode-session"},
    }));
    let reg = over(ProviderRegistry::new(keys(&[])).with_custom(custom), &t);
    for spec in [
        "go-claude:m",
        "go-muse:m",
        "named-responses:m",
        "named-chat:m",
    ] {
        let r = reg.resolve(spec).unwrap();
        let req = request(r.model())
            .with_routing_key("session-1")
            .with_agent("helper-1");
        collect(r.provider().stream(req)).await;
        let sent = t.requests().pop().expect("one request");
        let header = sent.header("x-opencode-session");
        assert_eq!(header, Some("session-1/helper-1"), "{spec}");
        assert_eq!(sent.header("x-claude-code-agent-id"), None, "{spec}");
    }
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

/// A header name HTTP cannot carry (empty, a space, a delimiter), as
/// `sessionHeader` or in `headers`, fails the provider's resolve: the error
/// names the provider and where the name was set, the providers.json key or
/// the field of an entry the host built in Rust. Sent, every request would
/// fail with the HTTP client's own error, naming neither.
#[test]
fn a_header_name_http_cannot_carry_fails_the_resolve() {
    let custom = entries(json!({
        "empty": {"baseURL": "http://gw/v1", "sessionHeader": ""},
        "spaced": {"type": "anthropic", "baseURL": "http://gw", "sessionHeader": "x session"},
        "fixed": {"baseURL": "http://gw/v1", "headers": {"x(a)": "v"}},
        "fine": {"baseURL": "http://gw/v1", "sessionHeader": "x-session", "headers": {"X-Team": "a"}},
    }))
    .with_entry(
        "typed",
        CustomProviderConfig::openai("http://gw/v1").with_session_header(""),
    )
    .with_entry(
        "typed_fixed",
        CustomProviderConfig::anthropic("http://gw").with_header("x:a", "v"),
    );
    let reg = registry(keys(&[]), custom);
    // Each named up to its first character a name cannot hold, a `…`
    // marking the cut.
    for (name, from, header) in [
        ("empty", SetBy::File("sessionHeader"), ""),
        ("spaced", SetBy::File("sessionHeader"), "x…"),
        ("fixed", SetBy::File("headers"), "x…"),
        ("typed", SetBy::Host("session_header"), ""),
        ("typed_fixed", SetBy::Host("headers"), "x…"),
    ] {
        let spec = format!("{name}:m");
        let e = reg.resolve(&spec).expect_err(name);
        let ModelError::Unavailable { provider, .. } = &e else {
            panic!("{name}: {e:?}");
        };
        assert_eq!(provider, name);
        let refused = HeaderRefused::Name(header.into());
        assert_eq!(refused_header(&reg, &spec), Some((from, refused)), "{name}");
        haest_core::testing::assert_causes_said_once(&e);
    }
    assert!(reg.resolve("fine:m").is_ok());
}

/// A header value HTTP cannot carry (a control character but tab: a line
/// break, DEL), from providers.json or set in Rust, fails the provider's
/// resolve. The error names where it was set and the header, never the
/// value, which may be a key. A tab and a letter past ASCII go through.
#[test]
fn a_header_value_http_cannot_carry_fails_the_resolve() {
    let custom = entries(json!({
        "broken": {"baseURL": "http://gw/v1", "headers": {"X-Key": "sk-SECRET\r\nX-Evil: 1"}},
        "fine": {"baseURL": "http://gw/v1", "headers": {"X-Key": "sk-SECRET\tcafé"}},
    }))
    .with_entry(
        "typed",
        CustomProviderConfig::anthropic("http://gw").with_header("X-Key", "sk-SECRET\u{7f}"),
    );
    let reg = registry(keys(&[]), custom);
    for (name, from) in [
        ("broken", SetBy::File("headers")),
        ("typed", SetBy::Host("headers")),
    ] {
        let spec = format!("{name}:m");
        let e = reg.resolve(&spec).expect_err(name);
        let shown = format!("{e:?}\n{}", haest_core::error::report(&e));
        assert!(!shown.contains("sk-SECRET"), "{name}: {shown}");
        let refused = HeaderRefused::Value("X-Key".into());
        assert_eq!(refused_header(&reg, &spec), Some((from, refused)), "{name}");
    }
    assert!(reg.resolve("fine:m").is_ok());
}

/// The headers are checked before the entry's key is read: an entry whose
/// header HTTP cannot carry asks the host's key source nothing, so a key
/// command (haest-config's `Keys` runs one per `apiKeyEnv`) never runs for
/// a provider that cannot be used.
#[test]
fn a_header_http_cannot_carry_fails_before_the_key_is_asked_for() {
    let custom = entries(json!({
        "session": {"baseURL": "http://gw/v1", "apiKeyEnv": "GW_KEY", "sessionHeader": ""},
        "value": {"type": "anthropic", "baseURL": "http://gw", "apiKeyEnv": "GW_KEY",
            "headers": {"X-Team": "a\nb"}},
        "fine": {"baseURL": "http://gw/v1", "apiKeyEnv": "GW_KEY", "sessionHeader": "x-session"},
    }));
    let keys = AskedKeys::default();
    let reg = registry(keys.clone(), custom);
    for name in ["session", "value"] {
        let spec = format!("{name}:m");
        assert!(refused_header(&reg, &spec).is_some(), "{name}");
        assert_eq!(keys.take(), Vec::<String>::new(), "{name}");
    }
    // The recorder records: a usable entry asks for its key.
    assert!(reg.resolve("fine:m").is_ok());
    assert!(keys.take().contains(&"GW_KEY".to_owned()));
}

/// A refused name may be a whole pasted header line, whose value is a
/// secret: the error, as shown and in Debug output, has the name only up
/// to its first character HTTP does not take in one (a `:`, a space, a
/// tab, an `=`).
#[test]
fn a_refused_header_line_shows_its_name_and_never_its_value() {
    let line = "Authorization: Bearer sk-SECRET";
    let custom = entries(json!({
        "json": {"baseURL": "http://gw/v1", "headers": {"Authorization: Bearer sk-SECRET": "v"}},
        "json_spaced": {"baseURL": "http://gw/v1", "headers": {"Authorization Bearer sk-SECRET": "v"}},
        "json_tab": {"baseURL": "http://gw/v1", "headers": {"Authorization\tBearer sk-SECRET": "v"}},
    }))
    .with_entry(
        "rust",
        CustomProviderConfig::openai("http://gw/v1").with_session_header(line),
    )
    .with_entry(
        "rust_spaced",
        CustomProviderConfig::anthropic("http://gw")
            .with_session_header("Authorization Bearer sk-SECRET"),
    )
    .with_entry(
        "rust_equals",
        CustomProviderConfig::openai("http://gw/v1").with_header("Authorization=Bearer sk-SECRET", "v"),
    );
    let reg = registry(keys(&[]), custom);
    for name in [
        "json",
        "json_spaced",
        "json_tab",
        "rust",
        "rust_spaced",
        "rust_equals",
    ] {
        let e = reg.resolve(&format!("{name}:m")).expect_err(name);
        let shown = format!("{e:?}\n{}", haest_core::error::report(&e));
        assert!(!shown.contains("sk-SECRET"), "{name}: {shown}");
        assert!(!shown.contains("Bearer"), "{name}: {shown}");
        assert!(shown.contains("Authorization…"), "{name}: {shown}");
    }
}
