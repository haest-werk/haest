//! What every adapter shares: retries, refusals, a dead connection and
//! cancellation all end with exactly one `Done`, never a panic or a hang.

use std::{sync::Arc, time::Duration};

use haest_core::{
    messages::{ErrorKind, StopReason},
    provider::ProviderEvent,
};
use haest_http::{HttpClient, HttpError, Request, Response, async_trait};
use serde_json::json;

use crate::{
    RetryPolicy,
    compat::{CompatOptions, CompatProvider},
    driver::parse_args,
    testing::{FakeEnd, FakeHttp, FakeReply, chat_sse, collect, kinds, request},
};

mod base_urls;
mod clamp;

#[test]
fn tool_arguments_parse_blanks_are_empty_and_garbage_is_surfaced() {
    use serde_json::Value;
    assert_eq!(Value::Object(parse_args(r#"{"a":1}"#)), json!({"a": 1}));
    assert!(parse_args("  ").is_empty());
    assert_eq!(Value::Object(parse_args("5")), json!({"value": 5}));
    assert_eq!(
        Value::Object(parse_args("{bad")),
        json!({"_unparsed": "{bad"})
    );
}

fn quick() -> RetryPolicy {
    RetryPolicy {
        max_retries: 3,
        initial_delay: Duration::from_millis(1),
        max_delay: Duration::from_millis(2),
    }
}

fn provider(t: &FakeHttp) -> CompatProvider {
    CompatProvider::new(CompatOptions::new("local", "k"), t.clone()).with_retry(quick())
}

fn hello() -> FakeReply {
    FakeReply::sse(chat_sse(&[
        json!({"choices": [{"index": 0, "delta": {"content": "hi"}}]}),
    ]))
}

#[tokio::test]
async fn overload_rate_limit_and_a_dead_connection_are_retried_then_the_answer_streams() {
    let t = FakeHttp::new([
        FakeReply::status(529, r#"{"error":{"message":"overloaded"}}"#),
        FakeReply::status(429, "slow down").with_header("retry-after-ms", "1"),
        FakeReply::Error(HttpError::Connect("connection refused".into())),
        hello(),
    ]);
    let (events, msg) = collect(provider(&t).stream(request("m"))).await;
    assert_eq!(kinds(&events), ["text_delta", "done"]);
    assert_eq!(msg.stop_reason, StopReason::EndTurn);
    assert_eq!(msg.text(), "hi");
    assert_eq!(t.requests().len(), 4);
}

#[tokio::test]
async fn a_bad_request_is_not_retried_and_ends_as_an_error_naming_status_and_reason() {
    let t = FakeHttp::new([
        FakeReply::status(400, r#"{"error":{"message":"bad model id"}}"#),
        hello(),
    ]);
    let (events, msg) = collect(provider(&t).stream(request("m"))).await;
    assert_eq!(kinds(&events), ["done"]);
    assert_eq!(msg.stop_reason, StopReason::Error);
    let err = msg.error_message.unwrap();
    assert!(err.contains("400") && err.contains("bad model id"), "{err}");
    assert_eq!(t.requests().len(), 1);
}

/// A refusal says what sort of failure it was, so a host branches on a kind
/// where a person reads the words: OpenRouter's spent key limit (the message
/// seen on 2026-12-06) is `payment_required`, with the words kept whole.
#[tokio::test]
async fn a_refusal_names_its_kind_beside_its_words() {
    let spent = "This request requires more credits, or fewer max_tokens. You requested up to \
                 65536 tokens, but can only afford 39904.";
    for (status, body, kind) in [
        (
            402,
            json!({"error": {"message": spent, "code": 402}}),
            Some(ErrorKind::PaymentRequired),
        ),
        (
            402,
            json!({"error": {"message": "x", "metadata": {"error_type": "payment_required"}}}),
            Some(ErrorKind::PaymentRequired),
        ),
        (
            429,
            json!({"error": {"message": "x", "code": "insufficient_quota"}}),
            Some(ErrorKind::PaymentRequired),
        ),
        (
            401,
            json!({"error": {"message": "x"}}),
            Some(ErrorKind::Unauthorized),
        ),
        (
            400,
            json!({"error": {"message": "x", "code": "context_length_exceeded"}}),
            Some(ErrorKind::ContextLength),
        ),
        // OpenAI sends the generic type beside the specific code.
        (
            400,
            json!({"error": {"message": "x", "type": "invalid_request_error", "code": "context_length_exceeded"}}),
            Some(ErrorKind::ContextLength),
        ),
        // Anthropic: a generic type, and the phrase.
        (
            400,
            json!({"type": "error", "error": {"type": "invalid_request_error", "message": "prompt is too long: 250000 tokens > 200000 maximum"}}),
            Some(ErrorKind::ContextLength),
        ),
        (
            529,
            json!({"type": "error", "error": {"type": "overloaded_error", "message": "x"}}),
            Some(ErrorKind::Overloaded),
        ),
        (
            502,
            json!({"error": {"message": "x"}}),
            Some(ErrorKind::Overloaded),
        ),
        (
            400,
            json!({"type": "error", "error": {"type": "overloaded_error", "message": "x"}}),
            Some(ErrorKind::Overloaded),
        ),
        (
            400,
            json!({"error": {"message": "bad model id"}}),
            Some(ErrorKind::InvalidRequest),
        ),
        (418, json!({"error": {"message": "teapot"}}), None),
    ] {
        let t = FakeHttp::new([FakeReply::status(status, body.to_string())]);
        let (_, msg) = collect(
            provider(&t)
                .with_retry(RetryPolicy::none())
                .stream(request("m")),
        )
        .await;
        assert_eq!(msg.stop_reason, StopReason::Error, "{status} {body}");
        assert_eq!(msg.error_kind, kind, "{status} {body}");
        assert!(msg.error_message.is_some(), "{status} {body}");
    }
}

/// An error chunk in the middle of a stream (OpenRouter sends one after its
/// 200) names its kind too.
#[tokio::test]
async fn a_mid_stream_error_names_its_kind() {
    let t = FakeHttp::new([FakeReply::sse(chat_sse(&[
        json!({"choices": [{"index": 0, "delta": {"content": "hi"}}]}),
        json!({"error": {"code": 429, "message": "Rate limit exceeded",
               "metadata": {"error_type": "rate_limit_exceeded"}},
               "choices": [{"index": 0, "delta": {"content": ""}, "finish_reason": "error"}]}),
    ]))]);
    let (_, msg) = collect(provider(&t).stream(request("m"))).await;
    assert_eq!(msg.stop_reason, StopReason::Error);
    assert_eq!(msg.error_kind, Some(ErrorKind::RateLimited));
}

#[tokio::test]
async fn the_server_can_veto_a_retry() {
    let t = FakeHttp::new([
        FakeReply::status(500, "no").with_header("x-should-retry", "false"),
        hello(),
    ]);
    let (_, msg) = collect(provider(&t).stream(request("m"))).await;
    assert_eq!(msg.stop_reason, StopReason::Error);
    assert_eq!(t.requests().len(), 1);
}

#[tokio::test]
async fn retries_run_out() {
    let t = FakeHttp::new((0..4).map(|_| FakeReply::status(503, "")));
    let (_, msg) = collect(provider(&t).stream(request("m"))).await;
    assert_eq!(msg.stop_reason, StopReason::Error);
    assert!(msg.error_message.unwrap().contains("503"));
    assert_eq!(t.requests().len(), 4);
}

#[tokio::test]
async fn a_body_that_breaks_off_is_not_retried_and_keeps_what_streamed() {
    let broken =
        FakeReply::sse("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"par\"}}]}\n\n")
            .then(FakeEnd::Fail("connection reset".into()));
    let t = FakeHttp::new([broken, hello()]);
    let (_, msg) = collect(provider(&t).stream(request("m"))).await;
    assert_eq!(msg.stop_reason, StopReason::Error);
    // The cause reaches the human.
    assert!(
        msg.error_message
            .as_ref()
            .unwrap()
            .contains("connection reset")
    );
    assert_eq!(msg.text(), "par");
    assert_eq!(t.requests().len(), 1);
}

#[tokio::test]
async fn cancelling_during_a_retry_backoff_ends_as_aborted() {
    let t = FakeHttp::new([FakeReply::status(503, "")]);
    let slow = RetryPolicy {
        max_retries: 3,
        initial_delay: Duration::from_secs(3600),
        max_delay: Duration::from_secs(3600),
    };
    let p = CompatProvider::new(CompatOptions::new("local", "k"), t.clone()).with_retry(slow);
    let req = request("m");
    let cancel = req.cancel.clone();
    let stream = p.stream(req);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel.cancel();
    });
    let (_, msg) = tokio::time::timeout(Duration::from_secs(5), collect(stream))
        .await
        .expect("cancel ends the stream promptly");
    assert_eq!(msg.stop_reason, StopReason::Aborted);
    assert_eq!(msg.error_message, None);
}

/// A started answer that goes silent: with a stall timeout it ends as an
/// error, the text so far kept and nothing retried; without one it waits.
#[tokio::test]
async fn a_stall_timeout_ends_a_silent_stream_and_none_is_the_default() {
    let open = || {
        FakeReply::sse("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\n\n")
            .then(FakeEnd::Hang)
    };
    let t = FakeHttp::new([open(), hello()]);
    let p = provider(&t).with_stall_timeout(Duration::from_millis(20));
    let (_, msg) = tokio::time::timeout(Duration::from_secs(5), collect(p.stream(request("m"))))
        .await
        .expect("the stall timeout ends a silent stream");
    assert_eq!(msg.stop_reason, StopReason::Error);
    assert_eq!(msg.text(), "hi");
    let why = msg.error_message.unwrap_or_default();
    assert!(why.contains("sent nothing for 20ms"), "{why}");
    assert_eq!(t.requests().len(), 1, "a started answer is never retried");

    let t = FakeHttp::new([open()]);
    let waits = tokio::time::timeout(
        Duration::from_millis(200),
        collect(provider(&t).stream(request("m"))),
    )
    .await;
    assert!(waits.is_err(), "no stall timeout unless one is set");
}

#[tokio::test]
async fn a_cancelled_stream_ends_with_done_even_while_the_body_hangs() {
    // No `[DONE]`: only cancellation ends this body.
    let open =
        FakeReply::sse("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\n\n");
    let t = FakeHttp::new([open.then(FakeEnd::Hang)]);
    let req = request("m");
    let cancel = req.cancel.clone();
    let mut stream = provider(&t).stream(req);
    use futures::StreamExt;
    let first = stream.next().await;
    assert_eq!(first, Some(ProviderEvent::TextDelta("hi".into())));
    cancel.cancel();
    let Some(ProviderEvent::Done(msg)) = stream.next().await else {
        panic!("no Done")
    };
    assert_eq!(msg.stop_reason, StopReason::Aborted);
    assert_eq!(msg.text(), "hi");
    assert_eq!(stream.next().await, None);
}

/// A server that sends one line past the cap, in 64 KiB chunks, and never ends it.
#[tokio::test]
async fn a_line_past_the_cap_ends_the_stream_as_the_cap_error() {
    let chunk = haest_http::Bytes::from(vec![b'x'; 64 * 1024]);
    let mut chunks = vec![haest_http::Bytes::from_static(b"data: ")];
    chunks.extend(std::iter::repeat_n(chunk, (16 << 20 >> 16) + 1));
    let t = FakeHttp::new([FakeReply::Response {
        status: 200,
        headers: Vec::new(),
        chunks,
        end: FakeEnd::Hang,
    }]);
    let stream = provider(&t).stream(request("m"));
    let (events, msg) = tokio::time::timeout(Duration::from_secs(30), collect(stream))
        .await
        .expect("the cap ends the stream, though the line never does");
    assert_eq!(kinds(&events), ["done"]);
    assert_eq!(msg.stop_reason, StopReason::Error);
    assert_eq!(
        msg.error_message,
        Some(crate::sse::TooLong.to_string()),
        "the cap ended it, not another failure"
    );
}

/// A server that takes every request and never sends a status.
#[derive(Default)]
pub(crate) struct Silent(pub(crate) std::sync::atomic::AtomicUsize);

#[async_trait]
impl HttpClient for Silent {
    async fn send(&self, _req: Request) -> Result<Response, HttpError> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        std::future::pending().await
    }
}

#[tokio::test]
async fn a_try_with_no_status_in_time_counts_as_unanswered_and_is_retried() {
    let silent = Arc::new(Silent::default());
    let retry = RetryPolicy {
        max_retries: 1,
        ..quick()
    };
    let p = CompatProvider::new(CompatOptions::new("local", "k"), silent.clone())
        .with_retry(retry)
        .with_headers_timeout(Duration::from_millis(20));
    let (_, msg) = tokio::time::timeout(Duration::from_secs(5), collect(p.stream(request("m"))))
        .await
        .expect("the headers timeout ends a silent server's wait");
    assert_eq!(msg.stop_reason, StopReason::Error);
    assert_eq!(silent.0.load(std::sync::atomic::Ordering::SeqCst), 2);
}
