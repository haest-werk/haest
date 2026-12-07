//! Sending one model request: retries the way the official SDKs do
//! ([`RetryPolicy`]), and turns a refused request into the message the human
//! sees. Also the request shape every dialect shares: the URL, the headers,
//! a JSON POST.
//!
//! Only the request is retried. Once the stream has started, a failure ends the
//! message with `StopReason::Error`: a retry would replay text already shown.

mod refusal;
mod shell;

use std::{
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hasher},
    time::Duration,
};

use futures::StreamExt;
use haest_core::error::report;
use haest_http::{
    __private::{authority, join_path},
    Body, HttpClientRef, HttpError, Request, Response, check_endpoint_url,
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::retry::{RetryPolicy, retry_after, should_retry};

pub(crate) use refusal::{Refusal, SendError, kind_of_event};
pub(crate) use shell::{endpoint_options, sender_provider};

/// How long one try of a model call waits for its status and headers unless
/// a provider or the registry is told otherwise (`with_headers_timeout`;
/// haest's `[timeouts] model_headers`): ten minutes, as long as the SDKs
/// allow.
pub const HEADERS_TIMEOUT: Duration = Duration::from_secs(600);

/// How long an answer's stream, once started, may send nothing unless a
/// provider or the registry is told otherwise (`with_stall_timeout`;
/// haest's `[timeouts] model_stall`): two minutes. Any byte counts, so a
/// provider's keep-alive (Anthropic's `ping` event, OpenRouter's comment
/// lines) holds it off.
pub const STALL_TIMEOUT: Duration = Duration::from_secs(120);

/// How a provider sends its requests: the HTTP client, the retry policy, how
/// long one try waits for its status and headers, and how long an answer's
/// stream may go silent. Every provider holds one; `with_retry`,
/// `with_headers_timeout` and `with_stall_timeout` set it.
#[derive(Debug, Clone)]
pub(crate) struct Sender {
    pub(crate) http: HttpClientRef,
    pub(crate) retry: RetryPolicy,
    pub(crate) headers_timeout: Duration,
    /// None: an answer's stream may go silent for as long as the turn runs.
    pub(crate) stall_timeout: Option<Duration>,
}

impl Sender {
    /// Over `http`, with the default [`RetryPolicy`], [`HEADERS_TIMEOUT`]
    /// and [`STALL_TIMEOUT`].
    pub(crate) fn new(http: HttpClientRef) -> Self {
        Self {
            http,
            retry: RetryPolicy::default(),
            headers_timeout: HEADERS_TIMEOUT,
            stall_timeout: Some(STALL_TIMEOUT),
        }
    }

    /// POST until the server answers 2xx, a refusal is final, or the retries
    /// run out.
    ///
    /// A URL with an `@` past its host, or with no host, is never sent to
    /// ([`check_endpoint_url`]): a base URL whose password holds an
    /// unescaped `/`, `?` or `#` reads to a URL parser as another host, and
    /// so does the first part of the path of a URL with no host.
    pub(crate) async fn send(
        &self,
        req: &Request,
        cancel: &CancellationToken,
    ) -> Result<Response, SendError> {
        check_endpoint_url(&req.url).map_err(|refused| refused.to_string())?;
        let retry = &self.retry;
        let mut attempt = 0;
        loop {
            if cancel.is_cancelled() {
                return Err(SendError::Failed(ABORTED.into()));
            }
            let sent = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(SendError::Failed(ABORTED.into())),
                sent = self.try_once(req) => sent,
            };
            let retries_left = attempt < retry.max_retries;
            match sent {
                Ok(mut resp) if resp.is_success() => {
                    if let Some(stall) = self.stall_timeout {
                        let body = std::mem::take(&mut resp.body);
                        resp.body = stall_guarded(body, stall);
                    }
                    return Ok(resp);
                }
                Ok(resp) if retries_left && should_retry(&resp) => {
                    let delay = retry_after(&resp).unwrap_or_else(|| retry.backoff(attempt));
                    drop(resp);
                    sleep(delay, cancel).await?;
                }
                Ok(resp) => return Err(SendError::Refused(refusal(resp, cancel).await)),
                Err(e) if retries_left && e.is_retryable() => {
                    sleep(retry.backoff(attempt), cancel).await?
                }
                Err(e) => return Err(SendError::Failed(report(&e))),
            }
            attempt += 1;
        }
    }

    /// One try: the answer's status and headers, or no answer within
    /// `headers_timeout` (dropping the request, which cancels it).
    async fn try_once(&self, req: &Request) -> Result<Response, HttpError> {
        let wait = self.headers_timeout;
        tokio::time::timeout(wait, self.http.send(req.clone()))
            .await
            .unwrap_or(Err(HttpError::Timeout(wait)))
    }
}

/// `body`, ended by an [`HttpError::Body`] when no chunk arrives for
/// `stall`: the answer has started, so the message ends as an error and is
/// never retried.
fn stall_guarded(body: Body, stall: Duration) -> Body {
    Body::from_stream(futures::stream::unfold(
        Some(body),
        move |body| async move {
            let mut body = body?;
            match tokio::time::timeout(stall, body.next()).await {
                Ok(Some(chunk)) => Some((chunk, Some(body))),
                Ok(None) => None,
                Err(_) => {
                    let silent = format!("the stream sent nothing for {stall:?}");
                    Some((Err(HttpError::Body(silent.into())), None))
                }
            }
        },
    ))
}

/// Why a request or its stream ended early when its cancel token fired. The
/// message is marked aborted and this text is never shown (haest-core's
/// `mark_stream_failed`); it only makes the end a failure.
pub(crate) const ABORTED: &str = "request aborted";

async fn sleep(delay: Duration, cancel: &CancellationToken) -> Result<(), String> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(ABORTED.into()),
        _ = tokio::time::sleep(delay) => Ok(()),
    }
}

/// The most an error body is read for its message.
const ERROR_BODY_CAP: usize = 64 * 1024;

/// `resp`'s body read to its end, and None; or, when it stopped short, why:
/// it broke off, `cancel` fired, or it ran past `cap` bytes. The bytes read
/// come back either way.
pub(crate) async fn read_body(
    resp: Response,
    cap: usize,
    cancel: &CancellationToken,
) -> (Vec<u8>, Option<String>) {
    let mut body = Vec::new();
    let mut stream = resp.body;
    loop {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return (body, Some(ABORTED.into())),
            next = stream.next() => next,
        };
        match next {
            None => return (body, None),
            Some(Err(e)) => return (body, Some(report(&e))),
            Some(Ok(chunk)) => body.extend_from_slice(&chunk),
        }
        if body.len() > cap {
            return (body, Some(format!("the response ran past {cap} bytes")));
        }
    }
}

/// What `resp`'s status and error body say.
async fn refusal(resp: Response, cancel: &CancellationToken) -> Refusal {
    let status = resp.status;
    // A body cut short still says what it said so far.
    let (body, _) = read_body(resp, ERROR_BODY_CAP, cancel).await;
    Refusal::new(status, &String::from_utf8_lossy(&body))
}

/// `n` random lowercase hex digits (a stand-in id for a tool call the server sent without one).
pub(crate) fn random_hex(n: usize) -> String {
    let mut out = String::new();
    while out.len() < n {
        let mut h = RandomState::new().build_hasher();
        h.write_usize(out.len());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out.truncate(n);
    out
}

/// OpenAI's own API: where both OpenAI dialects go when no base URL is set.
pub(crate) const OPENAI_URL: &str = "https://api.openai.com/v1";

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

/// A model call to one of the OpenAI dialects: `body` POSTed as JSON to `url`
/// with a bearer key, then the configured `extra` headers ([`configured`]).
pub(crate) fn bearer_post(
    url: String,
    api_key: &str,
    body: &Value,
    extra: &[(String, String)],
) -> Request {
    let req = Request::post(url)
        .with_header("authorization", format!("Bearer {api_key}"))
        .with_json(body)
        .with_header("accept", "application/json");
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

/// `req` sending the request's routing key (the conversation's session id) as
/// the header `name`, when the options name one and the request has a key;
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

/// What an options type's Debug output shows: a key as `<redacted>`, the
/// configured headers by name only (a proxy's key rides in one) and a
/// header name as a refused one shows (a pasted header line only up to its
/// name), a base URL without its `user:password@`.
pub(crate) use haest_http::__private::{HeaderNames, REDACTED, UrlDebug, shown_header_name};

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

    #[test]
    fn random_hex_has_the_asked_length_and_alphabet() {
        let id = random_hex(8);
        assert_eq!(id.len(), 8);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
