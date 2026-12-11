//! `with_max_tokens_clamp`: a 402 that says the key can only afford N output
//! tokens is sent once more with the output cap lowered to N, and says so.
//! Off by default; anything it cannot read is the refusal as it was.

use haest_core::{messages::StopReason, provider::ProviderEvent};
use serde_json::Value;

use super::{hello, provider};
use crate::{
    anthropic::{AnthropicOptions, AnthropicProvider},
    responses::{ResponsesOptions, ResponsesProvider},
    testing::{FakeHttp, FakeReply, collect, request, typed_sse},
};

fn cannot_afford(n: &str) -> FakeReply {
    says_cannot_afford(402, n)
}

/// OpenRouter's "can only afford" message, under any `status`.
fn says_cannot_afford(status: u16, n: &str) -> FakeReply {
    let message = format!(
        "This request requires more credits, or fewer max_tokens. You requested up to 4096 tokens, but can only afford {n}. To increase, visit https://openrouter.ai/settings/keys"
    );
    FakeReply::status(
        status,
        serde_json::json!({"error": {"code": status, "message": message}}).to_string(),
    )
}

fn cap_sent(t: &FakeHttp, nth: usize, field: &str) -> Option<u64> {
    let body: Value = serde_json::from_slice(&t.requests()[nth].body).ok()?;
    body.get(field)?.as_u64()
}

fn clamps(events: &[ProviderEvent]) -> Vec<(u32, u32)> {
    events
        .iter()
        .filter_map(|ev| match ev {
            ProviderEvent::MaxTokensClamped { from, to } => Some((*from, *to)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn on_a_402_that_names_what_the_key_affords_is_sent_once_more_at_that_cap() {
    let t = FakeHttp::new([cannot_afford("1234"), hello()]);
    let p = provider(&t).with_max_tokens_clamp(true);
    let (events, msg) = collect(p.stream(request("m").with_max_tokens(4096))).await;
    assert_eq!(msg.stop_reason, StopReason::EndTurn);
    assert_eq!(t.requests().len(), 2);
    assert_eq!(cap_sent(&t, 0, "max_tokens"), Some(4096));
    assert_eq!(cap_sent(&t, 1, "max_tokens"), Some(1234));
    assert_eq!(clamps(&events), [(4096, 1234)]);
}

/// Only a cap the request set is lowered (Jonas, 2026-12-11): one that set
/// none is not given one, and its 402 is the refusal.
#[tokio::test]
async fn a_request_with_no_cap_is_not_sent_again() {
    let t = FakeHttp::new([cannot_afford("1234"), hello()]);
    let p = provider(&t).with_max_tokens_clamp(true);
    let (events, msg) = collect(p.stream(request("m"))).await;
    assert_eq!(msg.stop_reason, StopReason::Error);
    assert_eq!(t.requests().len(), 1);
    assert_eq!(cap_sent(&t, 0, "max_tokens"), None);
    assert!(clamps(&events).is_empty());
}

#[tokio::test]
async fn the_responses_dialect_lowers_its_own_field() {
    let t = FakeHttp::new([cannot_afford("1234"), hello()]);
    let p = ResponsesProvider::new(ResponsesOptions::new("o", "k"), t.clone())
        .with_retry(super::quick())
        .with_max_tokens_clamp(true);
    let _ = collect(p.stream(request("m").with_max_tokens(4096))).await;
    assert_eq!(t.requests().len(), 2);
    assert_eq!(cap_sent(&t, 1, "max_output_tokens"), Some(1234));
    assert_eq!(cap_sent(&t, 1, "max_tokens"), None);
}

/// Off (the default), unreadable, nothing to lower, or a second 402: the
/// refusal as the API said it, after one request (two for the last).
#[tokio::test]
async fn anything_else_is_the_refusal_as_it_was() {
    let cases: [(bool, FakeReply, u32, usize); 6] = [
        (false, cannot_afford("1234"), 4096, 1),
        (true, cannot_afford("lots"), 4096, 1),
        (true, cannot_afford("1,234"), 4096, 1),
        (true, cannot_afford("0"), 4096, 1),
        (true, cannot_afford("4096"), 4096, 1),
        (
            true,
            FakeReply::status(402, r#"{"error":{"message":"Insufficient credits"}}"#),
            4096,
            1,
        ),
    ];
    for (on, reply, max, sent) in cases {
        let t = FakeHttp::new([reply, cannot_afford("10"), hello()]);
        let p = provider(&t).with_max_tokens_clamp(on);
        let (events, msg) = collect(p.stream(request("m").with_max_tokens(max))).await;
        assert_eq!(msg.stop_reason, StopReason::Error, "on={on}");
        assert!(msg.error_message.unwrap().contains("402"));
        assert_eq!(t.requests().len(), sent, "on={on}");
        assert!(clamps(&events).is_empty(), "on={on}");
    }
    // Lowered once; a second 402 is final, and the clamp was still said.
    let t = FakeHttp::new([cannot_afford("2000"), cannot_afford("1000"), hello()]);
    let p = provider(&t).with_max_tokens_clamp(true);
    let (events, msg) = collect(p.stream(request("m").with_max_tokens(4096))).await;
    assert_eq!(msg.stop_reason, StopReason::Error);
    assert_eq!(t.requests().len(), 2);
    assert_eq!(clamps(&events), [(4096, 2000)]);
}

#[tokio::test]
async fn a_fractional_amount_is_floored() {
    let t = FakeHttp::new([cannot_afford("1234.9"), hello()]);
    let p = provider(&t).with_max_tokens_clamp(true);
    let (events, _) = collect(p.stream(request("m").with_max_tokens(4096))).await;
    assert_eq!(cap_sent(&t, 1, "max_tokens"), Some(1234));
    assert_eq!(clamps(&events), [(4096, 1234)]);
}

/// Only a 402 is the key's credit: the same words under another refusal
/// lower nothing.
#[tokio::test]
async fn the_phrase_under_another_status_is_not_clamped() {
    for status in [400, 403, 413] {
        let t = FakeHttp::new([says_cannot_afford(status, "1234"), hello()]);
        let p = provider(&t).with_max_tokens_clamp(true);
        let (events, msg) = collect(p.stream(request("m").with_max_tokens(4096))).await;
        assert_eq!(msg.stop_reason, StopReason::Error, "{status}");
        assert_eq!(t.requests().len(), 1, "{status}");
        assert!(clamps(&events).is_empty(), "{status}");
    }
}

fn anthropic(t: &FakeHttp) -> AnthropicProvider {
    AnthropicProvider::new(AnthropicOptions::new("anthropic", "k"), t.clone())
        .with_retry(super::quick())
        .with_max_tokens_clamp(true)
}

/// The Messages API always sends `max_tokens` (32,000 when the request set
/// none), but that default is the dialect's, not the caller's: it is never
/// lowered (R1, every dialect).
#[tokio::test]
async fn the_anthropic_default_cap_is_not_clamped() {
    let t = FakeHttp::new([cannot_afford("1234"), hello()]);
    let (events, msg) = collect(anthropic(&t).stream(request("m"))).await;
    assert_eq!(msg.stop_reason, StopReason::Error);
    assert_eq!(t.requests().len(), 1);
    assert!(clamps(&events).is_empty());
}

#[tokio::test]
async fn an_anthropic_cap_the_caller_set_is_clamped() {
    let answer = FakeReply::sse(typed_sse(&[serde_json::json!({"type": "message_stop"})]));
    let t = FakeHttp::new([cannot_afford("1234"), answer]);
    let (events, _) = collect(anthropic(&t).stream(request("m").with_max_tokens(4096))).await;
    assert_eq!(t.requests().len(), 2);
    assert_eq!(cap_sent(&t, 1, "max_tokens"), Some(1234));
    assert_eq!(clamps(&events), [(4096, 1234)]);
}

/// A cap lowered to or below the thinking budget would be a request the
/// Messages API refuses (the budget must stay below `max_tokens`), a 400 in
/// place of the 402 that says why: the 402 stays the error, and says the
/// budget kept it.
#[tokio::test]
async fn a_cap_lowered_into_the_thinking_budget_is_not_sent() {
    use haest_core::provider::Effort;
    let t = FakeHttp::new([cannot_afford("2000"), hello()]);
    let req = request("claude-sonnet-4-5-20250929")
        .with_max_tokens(8000)
        .with_effort(Effort::High);
    let (events, msg) = collect(anthropic(&t).stream(req)).await;
    assert_eq!(cap_sent(&t, 0, "max_tokens"), Some(8000));
    assert_eq!(t.requests().len(), 1);
    assert_eq!(msg.stop_reason, StopReason::Error);
    assert!(clamps(&events).is_empty());
    let why = msg.error_message.unwrap();
    assert!(why.contains("402") && why.contains("7999"), "{why}");
}
