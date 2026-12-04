//! A stream cut short (an interrupt, a broken connection) never gets the
//! frame its provider counts the call in, while the provider still bills
//! what it took and generated: the answer books an estimate of that, marked
//! estimated, in each dialect. A stream that ends books the provider's own
//! count, never an estimate.

use std::collections::HashMap;

use futures::StreamExt;
use haest_core::{
    Agent, AgentDeps, AgentOptions, LoopEvent, SharedDeps, ShutWorkspace, Tools,
    caps::ConversationCaps,
    catalog::ModelPricing,
    ledger::{Ledger, NoLedgerHooks},
    messages::{AssistantMessage, StopReason, Usage},
    provider::{ProviderEvent, ProviderStream},
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::{
    AnthropicOptions, AnthropicProvider, CompatOptions, CompatProvider, ProviderRegistry,
    ResponsesOptions, ResponsesProvider, RetryPolicy,
    testing::{FakeEnd, FakeHttp, FakeReply, chat_sse, collect, request, typed_sse},
};

/// Characters in each streamed piece: 2 tokens at haest's ~4 a token.
const PIECE: &str = "abcdefgh";
/// Pieces streamed before the cut.
const PIECES: usize = 40;
/// The output those pieces are, at ~4 characters a token.
const STREAMED: u64 = (PIECES * PIECE.len() / 4) as u64;

/// The Done of `stream` once `cancel` cut it after `deltas` text deltas.
async fn cut_after(
    mut stream: ProviderStream,
    cancel: CancellationToken,
    deltas: usize,
) -> AssistantMessage {
    let mut seen = 0;
    while seen < deltas {
        match stream.next().await {
            Some(ProviderEvent::TextDelta(_)) => seen += 1,
            Some(ProviderEvent::Done(m)) => panic!("ended before the cut: {m:?}"),
            Some(_) => {}
            None => panic!("the stream ended without Done"),
        }
    }
    cancel.cancel();
    collect(stream).await.1
}

fn anthropic_start() -> Vec<Value> {
    vec![
        json!({"type": "message_start", "message": {"usage": {"input_tokens": 233, "cache_read_input_tokens": 1000, "output_tokens": 1}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
    ]
}

fn anthropic_pieces() -> impl Iterator<Item = Value> {
    (0..PIECES).map(|_| {
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": PIECE}})
    })
}

fn anthropic(t: &FakeHttp) -> AnthropicProvider {
    let price = ModelPricing::new(1.0, 0.1, 5.0);
    let opts = AnthropicOptions::new("anthropic", "k").with_pricing([("m", price)]);
    AnthropicProvider::new(opts, t.clone())
}

/// The bug as found: Ctrl+C after a streamed answer booked `233 in / 0 out`.
#[tokio::test]
async fn an_interrupted_anthropic_answer_books_the_output_that_streamed_as_an_estimate() {
    let mut events = anthropic_start();
    events.extend(anthropic_pieces());
    let t = FakeHttp::new([FakeReply::sse(typed_sse(&events)).then(FakeEnd::Hang)]);
    let req = request("m");
    let cancel = req.cancel.clone();
    let msg = cut_after(anthropic(&t).stream(req), cancel, PIECES).await;
    assert_eq!(msg.stop_reason, StopReason::Aborted);
    let u = &msg.usage;
    // The input is the provider's own, from `message_start`.
    assert_eq!((u.input, u.cache_read), (233, 1000));
    assert_eq!(u.output, STREAMED);
    assert!(u.estimated);
    // Priced with the output: 233 at $1, 1000 at $0.10, 80 at $5 a million.
    let cost = u.cost_usd.unwrap_or_default();
    assert!((cost - 0.000_733).abs() < 1e-12, "{cost}");
}

#[tokio::test]
async fn a_finished_anthropic_answer_books_the_providers_count_not_an_estimate() {
    let mut events = anthropic_start();
    events.extend(anthropic_pieces());
    events.push(json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 15}}));
    let t = FakeHttp::new([FakeReply::sse(typed_sse(&events))]);
    let (_, msg) = collect(anthropic(&t).stream(request("m"))).await;
    assert_eq!(msg.stop_reason, StopReason::EndTurn);
    assert_eq!((msg.usage.output, msg.usage.estimated), (15, false));
}

/// A tool call cut while its input streamed is dropped from the answer,
/// but the model wrote it, so its input counts toward the output, as does
/// the thinking before it.
#[tokio::test]
async fn a_broken_anthropic_stream_counts_the_thinking_and_the_half_written_tool_call() {
    let input = "{\"path\": \"src/main.rs\", \"content\": \"fn main() {}";
    let events = [
        json!({"type": "message_start", "message": {"usage": {"input_tokens": 50}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": PIECE}}),
        json!({"type": "content_block_start", "index": 1, "content_block": {"type": "tool_use", "id": "t1", "name": "Write", "input": {}}}),
        json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": input}}),
    ];
    let broken = FakeReply::sse(typed_sse(&events)).then(FakeEnd::Fail("connection reset".into()));
    let t = FakeHttp::new([broken]);
    let (_, msg) = collect(anthropic(&t).stream(request("m"))).await;
    assert_eq!(msg.stop_reason, StopReason::Error);
    assert_eq!(msg.tool_calls().count(), 0);
    let chars = PIECE.len() + "Write".len() + input.len();
    assert_eq!(msg.usage.output, chars.div_ceil(4) as u64);
    assert_eq!(msg.usage.input, 50);
    assert!(msg.usage.estimated);
}

fn chat_pieces() -> Vec<Value> {
    let mut chunks =
        vec![json!({"model": "m", "choices": [{"index": 0, "delta": {"role": "assistant"}}]})];
    chunks.extend(
        (0..PIECES).map(|_| json!({"choices": [{"index": 0, "delta": {"content": PIECE}}]})),
    );
    chunks
}

/// Chat Completions counts every token in its last chunk: a cut stream has
/// neither count, so the request's input is estimated too.
#[tokio::test]
async fn an_interrupted_chat_completions_answer_estimates_its_input_and_output() {
    // Without `[DONE]`: only the cut ends this body.
    let body: String = chat_sse(&chat_pieces()).replace("data: [DONE]\n\n", "");
    let t = FakeHttp::new([FakeReply::sse(body).then(FakeEnd::Hang)]);
    let provider = CompatProvider::new(CompatOptions::new("router", "k"), t.clone());
    let req = request("m");
    let cancel = req.cancel.clone();
    let msg = cut_after(provider.stream(req), cancel, PIECES).await;
    assert_eq!(msg.stop_reason, StopReason::Aborted);
    assert_eq!(msg.usage.output, STREAMED);
    // The request: "sys" and the user's "hi", a few tokens of JSON.
    assert!((1..100).contains(&msg.usage.input), "{:?}", msg.usage);
    assert!(msg.usage.estimated);
}

#[tokio::test]
async fn a_finished_chat_completions_answer_books_its_usage_chunk() {
    let mut chunks = chat_pieces();
    chunks.push(json!({"choices": [], "usage": {"prompt_tokens": 900, "completion_tokens": 12}}));
    let t = FakeHttp::new([FakeReply::sse(chat_sse(&chunks))]);
    let provider = CompatProvider::new(CompatOptions::new("router", "k"), t.clone());
    let (_, msg) = collect(provider.stream(request("m"))).await;
    let u = &msg.usage;
    assert_eq!((u.input, u.output, u.estimated), (900, 12, false));
}

/// A refused request was never answered: nothing is billed, nothing estimated.
#[tokio::test]
async fn a_refused_request_books_nothing() {
    let t = FakeHttp::new([FakeReply::status(400, r#"{"error":{"message":"bad"}}"#)]);
    let provider = CompatProvider::new(CompatOptions::new("router", "k"), t.clone());
    let (_, msg) = collect(provider.stream(request("m"))).await;
    assert_eq!(msg.stop_reason, StopReason::Error);
    assert_eq!(msg.usage, Usage::default());
}

fn responses_pieces() -> Vec<Value> {
    let mut events = vec![
        json!({"type": "response.created", "response": {"model": "m", "usage": null}}),
        json!({"type": "response.output_item.added", "output_index": 0, "item": {"type": "message"}}),
    ];
    events.extend(
        (0..PIECES).map(
            |_| json!({"type": "response.output_text.delta", "output_index": 0, "delta": PIECE}),
        ),
    );
    events
}

fn responses(t: &FakeHttp) -> ResponsesProvider {
    ResponsesProvider::new(ResponsesOptions::new("openai", "k"), t.clone())
}

#[tokio::test]
async fn an_interrupted_responses_answer_estimates_its_input_and_output() {
    let t = FakeHttp::new([FakeReply::sse(typed_sse(&responses_pieces())).then(FakeEnd::Hang)]);
    let req = request("m");
    let cancel = req.cancel.clone();
    let msg = cut_after(responses(&t).stream(req), cancel, PIECES).await;
    assert_eq!(msg.stop_reason, StopReason::Aborted);
    assert_eq!(msg.usage.output, STREAMED);
    assert!((1..100).contains(&msg.usage.input), "{:?}", msg.usage);
    assert!(msg.usage.estimated);
}

#[tokio::test]
async fn a_finished_responses_answer_books_its_completed_usage() {
    let mut events = responses_pieces();
    events.push(json!({"type": "response.completed", "response": {"usage": {"input_tokens": 700, "output_tokens": 9}}}));
    let t = FakeHttp::new([FakeReply::sse(typed_sse(&events))]);
    let (_, msg) = collect(responses(&t).stream(request("m"))).await;
    let u = &msg.usage;
    assert_eq!((u.input, u.output, u.estimated), (700, 9, false));
}

/// A `response.failed` says what the call used: that count is the
/// provider's own, no estimate.
#[tokio::test]
async fn a_failed_responses_answer_books_the_usage_it_carries() {
    let mut events = responses_pieces();
    events.push(json!({"type": "response.failed", "response": {"error": {"message": "server error"}, "usage": {"input_tokens": 700, "output_tokens": 30}}}));
    let t = FakeHttp::new([FakeReply::sse(typed_sse(&events))]);
    let (_, msg) = collect(responses(&t).stream(request("m"))).await;
    assert_eq!(msg.stop_reason, StopReason::Error);
    let u = &msg.usage;
    assert_eq!((u.input, u.output, u.estimated), (700, 30, false));
}

/// The loop takes an interrupted call's estimate as it takes any usage: the
/// turn's end carries it, marked, and the conversation's ledger is charged
/// what it cost.
#[tokio::test]
async fn an_interrupted_turn_books_the_estimate_on_its_end_and_the_ledger() {
    let mut events = anthropic_start();
    events.extend(anthropic_pieces());
    let t = FakeHttp::new([FakeReply::sse(typed_sse(&events)).then(FakeEnd::Hang)]);
    let keys = HashMap::from([("ANTHROPIC_API_KEY".to_string(), "k".to_string())]);
    let models = ProviderRegistry::new(keys)
        .with_http(t.clone())
        .with_retry(RetryPolicy::none());
    let ledger = Ledger::new(ConversationCaps::default(), NoLedgerHooks);
    let shared = SharedDeps::new(models, "/", ShutWorkspace).with_ledger(ledger.clone());
    let deps = AgentDeps::new(shared, Tools::new(), "sys");
    let mut agent = Agent::new(deps, AgentOptions::new("anthropic:claude-haiku-5-5"));
    let control = agent.control();
    let (mut deltas, mut spent) = (0, None);
    let mut sink = |ev: LoopEvent| match ev {
        LoopEvent::TextDelta { .. } => {
            deltas += 1;
            if deltas == PIECES {
                control.abort();
            }
        }
        LoopEvent::TurnEnd { usage, .. } => spent = Some(usage),
        _ => {}
    };
    let end = agent.run("hi", &mut sink).await;
    assert_eq!(end.stop_reason, StopReason::Aborted);
    let spent = spent.unwrap_or_default();
    assert_eq!((spent.input, spent.output), (233, STREAMED));
    assert!(spent.estimated);
    assert_eq!(Some(ledger.usd()), spent.cost_usd);
}
