//! A started answer that goes silent ends at the stall timeout; a provider's
//! keep-alive is not silence. On paused time: the minutes take no time.

use std::time::Duration;

use haest_core::{Provider, messages::StopReason};
use haest_http::{Body, Bytes, HttpClient, HttpError, Request, Response, async_trait};
use serde_json::json;

use crate::{
    STALL_TIMEOUT,
    anthropic::{AnthropicOptions, AnthropicProvider},
    compat::{CompatOptions, CompatProvider},
    testing::{FakeEnd, FakeHttp, FakeReply, chat_sse, collect, request, typed_sse},
};

fn silent() -> FakeReply {
    FakeReply::sse("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\n\n")
        .then(FakeEnd::Hang)
}

fn compat(http: impl HttpClient + 'static) -> CompatProvider {
    CompatProvider::new(CompatOptions::new("local", "k"), http)
}

/// A started answer that goes silent ends as an error after the stall
/// timeout, [`STALL_TIMEOUT`] unless set, the text so far kept and nothing
/// retried; None turns it off.
#[tokio::test(start_paused = true)]
async fn a_silent_stream_ends_at_the_stall_timeout_and_none_turns_it_off() {
    let t = FakeHttp::new([silent(), silent()]);
    let quick = compat(t.clone()).with_stall_timeout(Some(Duration::from_millis(20)));
    let (_, msg) = collect(quick.stream(request("m"))).await;
    assert_eq!(
        (msg.stop_reason, msg.text()),
        (StopReason::Error, "hi".into())
    );
    let why = msg.error_message.unwrap_or_default();
    assert!(why.contains("sent nothing for 20ms"), "{why}");
    assert_eq!(t.requests().len(), 1, "a started answer is never retried");

    let start = tokio::time::Instant::now();
    let (_, msg) = collect(compat(t.clone()).stream(request("m"))).await;
    assert_eq!(msg.stop_reason, StopReason::Error);
    assert_eq!(start.elapsed(), STALL_TIMEOUT, "the default");

    let off = compat(FakeHttp::new([silent()])).with_stall_timeout(None);
    let waits = tokio::time::timeout(Duration::from_secs(3600), collect(off.stream(request("m"))));
    assert!(waits.await.is_err(), "no stall timeout");
}

/// A 200 whose body sends each chunk after its wait.
struct Paced(Vec<(Duration, String)>);

#[async_trait]
impl HttpClient for Paced {
    async fn send(&self, _: Request) -> Result<Response, HttpError> {
        let chunks = self.0.clone().into_iter();
        let body = futures::stream::unfold(chunks, |mut chunks| async move {
            let (wait, text) = chunks.next()?;
            tokio::time::sleep(wait).await;
            Some((Ok(Bytes::from(text)), chunks))
        });
        Ok(Response::new(200, Body::from_stream(body)))
    }
}

/// `start`, then `keep_alive` three times, each a minute short of the stall
/// timeout, then `rest`: no gap reaches it, the whole wait is more than two
/// of it.
fn kept_alive(start: String, keep_alive: &str, rest: String) -> Paced {
    let beat = STALL_TIMEOUT - Duration::from_secs(60);
    let mut chunks = vec![(Duration::ZERO, start)];
    chunks.extend((0..3).map(|_| (beat, keep_alive.to_string())));
    chunks.push((Duration::ZERO, rest));
    Paced(chunks)
}

/// The answer, after the keep-alives, and how long it took.
async fn answer(provider: impl Provider) -> (StopReason, String, Duration) {
    let start = tokio::time::Instant::now();
    let (_, msg) = collect(provider.stream(request("m"))).await;
    (msg.stop_reason, msg.text(), start.elapsed())
}

#[tokio::test(start_paused = true)]
async fn anthropics_ping_events_hold_off_the_stall_timeout() {
    let start = typed_sse(&[
        json!({"type": "message_start", "message": {"usage": {"input_tokens": 5, "output_tokens": 1}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
    ]);
    let rest = typed_sse(&[
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "thought it over"}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 4}}),
        json!({"type": "message_stop"}),
    ]);
    let ping = "event: ping\ndata: {\"type\": \"ping\"}\n\n";
    let http = kept_alive(start, ping, rest);
    let p = AnthropicProvider::new(AnthropicOptions::new("anthropic", "k"), http);
    let (stop, text, took) = answer(p).await;
    assert_eq!(
        (stop, text.as_str()),
        (StopReason::EndTurn, "thought it over")
    );
    assert!(took > 2 * STALL_TIMEOUT, "{took:?}");
}

#[tokio::test(start_paused = true)]
async fn openrouters_comment_lines_hold_off_the_stall_timeout() {
    let start = String::new();
    let rest = chat_sse(&[
        json!({"choices": [{"index": 0, "delta": {"content": "routed"}}]}),
        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}),
    ]);
    let http = kept_alive(start, ": OPENROUTER PROCESSING\n\n", rest);
    let (stop, text, took) = answer(compat(http)).await;
    assert_eq!((stop, text.as_str()), (StopReason::EndTurn, "routed"));
    assert!(took > 2 * STALL_TIMEOUT, "{took:?}");
}
