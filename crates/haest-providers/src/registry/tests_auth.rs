//! A built-in Anthropic credential's wire shape: an API key, a gateway's
//! bearer token, and a Claude.ai subscription's OAuth token.

use haest_core::{KeySource, ModelError};
use haest_http::Request;

use super::{
    tests::{keys, over, registry},
    *,
};
use crate::{
    AnthropicOptions,
    send::AuthScheme,
    testing::{FakeHttp, collect, ok_reply, request},
};

/// The request `pairs` sends, when the provider resolves.
async fn request_with(pairs: &[(&str, &str)]) -> Request {
    let t = FakeHttp::new([ok_reply("anthropic:")]);
    let reg = over(ProviderRegistry::new(keys(pairs)), &t);
    let r = reg
        .resolve("anthropic:claude-sonnet-5-5")
        .expect("resolves");
    let req = request(r.model()).with_routing_key("session-1");
    let _ = collect(r.provider().stream(req)).await;
    t.requests().pop().expect("one request")
}

#[tokio::test]
async fn a_claude_ai_oauth_token_is_a_bearer_token_with_claude_codes_headers() {
    let req = request_with(&[
        ("CLAUDE_CODE_OAUTH_TOKEN", "oauth-token"),
        ("ANTHROPIC_API_KEY", "api-key"),
    ])
    .await;
    assert_eq!(req.header("authorization"), Some("Bearer oauth-token"));
    assert_eq!(req.header("x-api-key"), None);
    assert_eq!(req.header("x-claude-code-session-id"), Some("session-1"));
    assert_eq!(req.header("x-app"), Some("cli"));
    assert_eq!(
        req.header("anthropic-dangerous-direct-browser-access"),
        Some("true")
    );
    let user_agent = req.header("user-agent").unwrap_or_default();
    assert!(user_agent.starts_with("claude-cli/"), "{user_agent}");
    assert!(user_agent.ends_with(" (external, cli)"), "{user_agent}");
    let betas = req.header("anthropic-beta").unwrap_or_default();
    for beta in ["claude-code-20250219", "oauth-2025-04-20"] {
        assert!(betas.split(',').any(|b| b.trim() == beta), "{betas}");
    }
}

/// T143: Claude Code's session header names the conversation, so a
/// subagent's request sends the conversation's key there as it is, and
/// its own name as `x-claude-code-agent-id`, as Claude Code sends a
/// subagent's. Main's sends no agent id.
#[tokio::test]
async fn a_subagents_oauth_request_names_the_conversation_and_itself() {
    let t = FakeHttp::new([ok_reply("anthropic:"), ok_reply("anthropic:")]);
    let pairs = [("CLAUDE_CODE_OAUTH_TOKEN", "oauth-token")];
    let reg = over(ProviderRegistry::new(keys(&pairs)), &t);
    let r = reg
        .resolve("anthropic:claude-sonnet-5-5")
        .expect("resolves");
    let main = request(r.model()).with_routing_key("session-1");
    let _ = collect(r.provider().stream(main.clone())).await;
    let _ = collect(r.provider().stream(main.with_agent("helper-1"))).await;
    let sent = t.requests();
    let headers = |name: &str| -> Vec<_> { sent.iter().map(|r| r.header(name)).collect() };
    assert_eq!(
        headers("x-claude-code-session-id"),
        [Some("session-1"), Some("session-1")]
    );
    assert_eq!(headers("x-claude-code-agent-id"), [None, Some("helper-1")]);
}

#[tokio::test]
async fn a_gateway_bearer_token_wins_and_gets_no_claude_code_headers() {
    let req = request_with(&[
        ("ANTHROPIC_AUTH_TOKEN", "gateway-token"),
        ("CLAUDE_CODE_OAUTH_TOKEN", "oauth-token"),
        ("ANTHROPIC_API_KEY", "api-key"),
    ])
    .await;
    assert_eq!(req.header("authorization"), Some("Bearer gateway-token"));
    assert_eq!(req.header("x-api-key"), None);
    for header in [
        "user-agent",
        "x-app",
        "anthropic-beta",
        "anthropic-dangerous-direct-browser-access",
        "x-claude-code-session-id",
    ] {
        assert_eq!(req.header(header), None, "{header}");
    }
}

#[tokio::test]
async fn an_api_key_keeps_the_x_api_key_header_it_always_had() {
    let req = request_with(&[("ANTHROPIC_API_KEY", "api-key")]).await;
    assert_eq!(req.header("x-api-key"), Some("api-key"));
    assert_eq!(req.header("authorization"), None);
}

#[test]
fn a_failed_oauth_token_source_does_not_fall_back_to_the_api_key() {
    struct Failed;
    impl KeySource for Failed {
        fn key(&self, name: &str) -> Option<String> {
            (name == "ANTHROPIC_API_KEY").then(|| "api-key".into())
        }
        fn why_none(&self, name: &str) -> Option<String> {
            (name == "CLAUDE_CODE_OAUTH_TOKEN")
                .then(|| "CLAUDE_CODE_OAUTH_TOKEN_COMMAND: exit 3".to_string())
        }
    }
    let reg = registry(Failed, CustomProviders::new());
    match reg.resolve("anthropic:claude-sonnet-5-5") {
        Err(ModelError::Unavailable { provider, source }) => {
            assert_eq!(provider, "anthropic");
            assert!(source.to_string().contains("exit 3"), "{source}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn debug_shows_the_auth_scheme_and_never_the_credential() {
    let mut opts = AnthropicOptions::new("anthropic", "oauth-secret");
    opts.auth_scheme = AuthScheme::OAuthBearer;
    let shown = format!("{opts:?}");
    assert!(shown.contains("auth_scheme: OAuthBearer"), "{shown}");
    assert!(!shown.contains("oauth-secret"), "{shown}");
}

#[test]
fn with_no_credential_the_missing_api_key_is_named_as_before() {
    let reg = registry(keys(&[]), CustomProviders::new());
    match reg.resolve("anthropic:claude-sonnet-5-5") {
        Err(ModelError::MissingKey { key, .. }) => assert_eq!(key, "ANTHROPIC_API_KEY"),
        other => panic!("{other:?}"),
    }
}
