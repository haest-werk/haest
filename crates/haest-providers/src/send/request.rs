//! The request shape every dialect shares: the URL, the headers, a JSON
//! POST, and which hosts are OpenAI's own.

use haest_http::{
    __private::{authority, join_path},
    Request,
};
use serde_json::Value;

/// OpenAI's own API: where both OpenAI dialects go when no base URL is set.
pub(crate) const OPENAI_URL: &str = "https://api.openai.com/v1";

/// How a provider authenticates a request: the header its credential goes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuthScheme {
    /// `x-api-key`, an Anthropic API key.
    ApiKey,
    /// `Authorization: Bearer`, an API key for OpenAI's API or a gateway's.
    Bearer,
    /// `Authorization: Bearer`, a Claude.ai subscription's OAuth token: the
    /// OAuth beta and Claude Code's client headers go with it.
    OAuthBearer,
}

/// Whether `url`'s host is `domain` or under it: `api.openai.com` and
/// `eu.api.openai.com` are under `api.openai.com`, `api.openai.com.evil` is
/// not. The userinfo (`user:password@`) and port are not part of the host,
/// and a trailing dot is ignored.
pub(crate) fn host_is(url: &str, domain: &str) -> bool {
    let authority = &url[authority(url)];
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = host_port.split(':').next().unwrap_or(host_port);
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host.strip_suffix(domain)
        .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('.'))
}

/// Whether an OpenAI dialect with `base_url` reaches OpenAI's own API: none
/// set ([`OPENAI_URL`]), or a host of `api.openai.com` or under it (a
/// regional one such as `eu.api.openai.com`). Only there does a field that
/// only OpenAI documents (`prompt_cache_key`, from a request's partition key)
/// go out; an unknown server may refuse a field it does not know.
pub(crate) fn is_openai_api(base_url: Option<&str>) -> bool {
    base_url.is_none_or(|url| host_is(url, "api.openai.com"))
}

/// `path` under `base` (None = `default`), however many slashes its path
/// ends in, and before its query: a gateway's key or an `api-version` there
/// stays the query (haest-http's `join_path`).
pub(crate) fn endpoint(base: Option<&str>, default: &str, path: &str) -> String {
    join_path(base.unwrap_or(default), path)
}

/// A model call to `url`: `body` POSTed as JSON, authenticated by `scheme`
/// with `credential`, then the configured `extra` headers ([`configured`]).
pub(crate) fn json_post(
    url: String,
    scheme: AuthScheme,
    credential: &str,
    body: &Value,
    extra: &[(String, String)],
) -> Request {
    let req = Request::post(url)
        .with_json(body)
        .with_header("accept", "application/json");
    let req = match scheme {
        AuthScheme::ApiKey => req.with_header("x-api-key", credential),
        AuthScheme::Bearer => req.with_header("authorization", format!("Bearer {credential}")),
        AuthScheme::OAuthBearer => req.with_header("authorization", format!("Bearer {credential}")),
    };
    configured(req, extra)
}

/// `req` with the configured `extra` headers over the dialect's own: one of
/// the same name, in any case, replaces it ([`Request::with_header`]; a
/// header sent twice reaches the server as two values, and one that reads the
/// first never sees the configured one).
pub(crate) fn configured(req: Request, extra: &[(String, String)]) -> Request {
    extra
        .iter()
        .fold(req, |req, (name, value)| req.with_header(name, value))
}

/// `req` sending `routing_key` (the agent's, or on a Claude.ai subscription
/// the conversation's) as the header `name`, when the options name one and
/// the request has a key;
/// otherwise `req` as it is. It goes on last, so it replaces a static header
/// of the same name ([`Request::with_header`]).
pub(crate) fn with_session_header(
    req: Request,
    name: Option<&str>,
    routing_key: Option<&str>,
) -> Request {
    match (name, routing_key) {
        (Some(name), Some(key)) => req.with_header(name, key),
        _ => req,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_openai_hosts_count_as_openais_api() {
        for ours in [
            None,
            Some("https://api.openai.com/v1"),
            Some("https://eu.api.openai.com/v1/"),
            Some("https://API.OpenAI.com:443/v1?x=1"),
        ] {
            assert!(is_openai_api(ours), "{ours:?}");
        }
        for theirs in [
            "https://openrouter.ai/api/v1",
            "http://localhost:1234/v1",
            "https://api.openai.com.evil.example/v1",
            "https://evil.example/api.openai.com/v1",
            "https://api.openai.com@evil.example/v1",
        ] {
            assert!(!is_openai_api(Some(theirs)), "{theirs}");
        }
    }

    #[test]
    fn a_host_is_its_domain_or_under_it() {
        for ours in [
            "https://opencode.ai",
            "https://opencode.ai/inference/go/openai/v1",
            "https://api.opencode.ai/v1",
            "https://OPENCODE.AI:443/v1?x=1",
            "https://opencode.ai./v1",
            "https://user:pass@opencode.ai/v1",
        ] {
            assert!(host_is(ours, "opencode.ai"), "{ours}");
        }
        for theirs in [
            "https://notopencode.ai/v1",
            "https://opencode.ai.evil.example/v1",
            "https://evil.example/opencode.ai/v1",
            "https://opencode.ai@evil.example/v1",
            "http://localhost:1234/v1",
        ] {
            assert!(!host_is(theirs, "opencode.ai"), "{theirs}");
        }
    }
}
