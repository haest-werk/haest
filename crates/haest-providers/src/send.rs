//! Sending one model request: retries the way the official SDKs do
//! ([`RetryPolicy`]), and turns a refused request into the message the human
//! sees. The request shape every dialect shares (the URL, the headers, a
//! JSON POST) is in request.rs.
//!
//! Only the request is retried. Once the stream has started, a failure ends the
//! message with `StopReason::Error`: a retry would replay text already shown.

mod clamp;
mod refusal;
mod request;
mod shell;

use std::{
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hasher},
    time::Duration,
};

use futures::StreamExt;
use haest_core::{error::report, provider::ProviderEvent};
use haest_http::{Body, HttpClientRef, HttpError, Request, Response, check_endpoint_url};
use tokio_util::sync::CancellationToken;

use crate::retry::{RetryPolicy, retry_after, should_retry};
use clamp::Kept;

pub(crate) use refusal::{Refusal, SendError, kind_of_event};
pub(crate) use request::{
    AuthScheme, OPENAI_URL, configured, endpoint, host_is, is_openai_api, json_post,
    with_session_header,
};
pub(crate) use shell::{Endpoint, endpoint_options, sender_provider};

/// How long one try of a model call waits for its status and headers unless
/// a provider or the registry is told otherwise (`with_headers_timeout`;
/// haest's `[timeouts] model_headers`): ten minutes, as long as the SDKs
/// allow.
pub const HEADERS_TIMEOUT: Duration = Duration::from_secs(600);

/// How long an answer's stream, once started, may send nothing unless a
/// provider or the registry is told otherwise (`with_stall_timeout`;
/// haest's `[timeouts] model_stall`): five minutes, room for a long think
/// or a proxy that buffers. Any byte counts, so a provider's keep-alive
/// (Anthropic's `ping` event, OpenRouter's comment lines) holds it off.
pub const STALL_TIMEOUT: Duration = Duration::from_secs(300);

/// How a provider sends its requests: the HTTP client, the retry policy, how
/// long one try waits for its status and headers, and how long an answer's
/// stream may go silent, and whether a 402 that names what the key affords
/// is sent again at that output cap. Every provider holds one; `with_retry`,
/// `with_headers_timeout`, `with_stall_timeout` and `with_max_tokens_clamp`
/// set it.
#[derive(Debug, Clone)]
pub(crate) struct Sender {
    pub(crate) http: HttpClientRef,
    pub(crate) retry: RetryPolicy,
    pub(crate) headers_timeout: Duration,
    /// None: an answer's stream may go silent for as long as the turn runs.
    pub(crate) stall_timeout: Option<Duration>,
    /// Off: a 402 that says the key can only afford N output tokens is final.
    pub(crate) clamp_max_tokens: bool,
    /// The request body's output cap field in this dialect.
    pub(crate) max_tokens_field: &'static str,
}

impl Sender {
    /// Over `http`, with the default [`RetryPolicy`], [`HEADERS_TIMEOUT`]
    /// and [`STALL_TIMEOUT`], and no clamp; a request's output cap is its
    /// body's `max_tokens_field`.
    pub(crate) fn new(http: HttpClientRef, max_tokens_field: &'static str) -> Self {
        Self {
            http,
            retry: RetryPolicy::default(),
            headers_timeout: HEADERS_TIMEOUT,
            stall_timeout: Some(STALL_TIMEOUT),
            clamp_max_tokens: false,
            max_tokens_field,
        }
    }

    /// This sender for one call whose caller set the output cap `cap`
    /// (`ProviderRequest::max_tokens`): the clamp lowers only a cap the
    /// caller set, never one the dialect filled in (the Messages API's
    /// 32,000 default), so with none it is off for this call.
    pub(crate) fn for_call(&self, cap: Option<u32>) -> Self {
        let mut sender = self.clone();
        sender.clamp_max_tokens &= cap.is_some_and(|cap| cap > 0);
        sender
    }

    /// POST until the server answers 2xx, a refusal is final, or the retries
    /// run out; beside the result, the [`ProviderEvent::MaxTokensClamped`]
    /// to stream before the answer, when the call was sent again lowered.
    ///
    /// With `clamp_max_tokens`, a 402 that says the key can only afford
    /// fewer output tokens than the request's cap is sent once more at that
    /// cap, with a retry budget of its own; the notice comes back also when
    /// that second call fails (it was sent).
    pub(crate) async fn send(
        &self,
        req: &Request,
        cancel: &CancellationToken,
    ) -> (Result<Response, SendError>, Option<ProviderEvent>) {
        let refusal = match self.retried(req, cancel).await {
            Err(SendError::Refused(refusal)) => refusal,
            first => return (first, None),
        };
        match self.lowered(req, &refusal) {
            Ok((again, notice)) => (self.retried(&again, cancel).await, Some(notice)),
            Err(Kept::Nothing) => (Err(SendError::Refused(refusal)), None),
            Err(Kept::Budget { to, budget }) => {
                let note = format!(
                    "not sent again at the {to} output tokens the key affords: \
                     that is not above the request's thinking budget of {budget}"
                );
                (Err(SendError::Refused(refusal.with_note(note))), None)
            }
        }
    }

    /// `req` lowered to the output cap `refusal` says the key affords, and
    /// the notice that says so; [`Kept::Nothing`] with the clamp off, or
    /// nothing to lower.
    fn lowered(&self, req: &Request, refusal: &Refusal) -> Result<(Request, ProviderEvent), Kept> {
        if !self.clamp_max_tokens {
            return Err(Kept::Nothing);
        }
        let to = refusal.affordable().ok_or(Kept::Nothing)?;
        let (again, from) = clamp::clamped(req, self.max_tokens_field, to)?;
        Ok((again, ProviderEvent::MaxTokensClamped { from, to }))
    }

    /// [`send`](Self::send)'s retries: POST until a 2xx, a final refusal, or
    /// the retries run out.
    ///
    /// A URL with an `@` past its host, or with no host, is never sent to
    /// ([`check_endpoint_url`]): a base URL whose password holds an
    /// unescaped `/`, `?` or `#` reads to a URL parser as another host, and
    /// so does the first part of the path of a URL with no host.
    async fn retried(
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

/// What an options type's Debug output shows: a key as `<redacted>`, the
/// configured headers by name only (a proxy's key rides in one) and a
/// header name as a refused one shows (a pasted header line only up to its
/// name), a base URL without its `user:password@`.
pub(crate) use haest_http::__private::{HeaderNames, REDACTED, UrlDebug, shown_header_name};

#[cfg(test)]
mod tests;
