//! The registry prices what Anthropic's and OpenAI's own APIs answer from
//! the catalog, since neither reports a cost; a providers.json entry of
//! either type adds its own prices over the catalog's.

use serde_json::json;

use super::{
    tests::{entries, keys, over},
    *,
};
use crate::{
    catalog::Catalog,
    testing::{FakeHttp, FakeReply, collect, request, typed_sse},
};

fn anthropic_answer(model: &str) -> FakeReply {
    FakeReply::sse(typed_sse(&[
        json!({"type": "message_start", "message": {"model": model, "usage": {"input_tokens": 1_000_000}}}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 0}}),
    ]))
}

fn responses_answer() -> FakeReply {
    let usage = json!({"input_tokens": 1_000_000, "output_tokens": 0});
    FakeReply::sse(typed_sse(&[
        json!({"type": "response.completed", "response": {"usage": usage}}),
    ]))
}

async fn cost(reg: &ProviderRegistry, spec: &str) -> Option<f64> {
    let resolved = reg.resolve(spec).unwrap();
    let (_, msg) = collect(resolved.provider().stream(request(resolved.model()))).await;
    msg.usage.cost_usd
}

#[tokio::test]
async fn direct_anthropic_and_openai_answers_are_priced_from_the_catalog() {
    let t = FakeHttp::new([
        anthropic_answer("claude-opus-5-5"),
        responses_answer(),
        anthropic_answer("claude-unknown"),
    ]);
    let k = keys(&[("ANTHROPIC_API_KEY", "k"), ("OPENAI_API_KEY", "k")]);
    let reg = over(ProviderRegistry::new(k), &t);
    let catalog = Catalog::builtin();
    for spec in ["anthropic:claude-opus-5-5", "openai:gpt-6.2-sol"] {
        let input = catalog.pricing(spec).unwrap().input;
        assert_eq!(
            cost(&reg, spec).await,
            Some(input),
            "1M input tokens of {spec}"
        );
    }
    assert_eq!(cost(&reg, "anthropic:claude-unknown").await, None);
}

/// GPT-6.3 Astra's catalog price reaches the booked spend (OpenAI's page,
/// 2026-12-12: $8 in, $0.40 cached, $10 for a 30 minute write, $40 out): a
/// run with no row booked $0. The over-272K band is not priced.
#[tokio::test]
async fn gpt_6_3_astra_books_its_input_cached_written_and_output_tokens_at_its_price() {
    let usage = json!({
        "input_tokens": 200_000,
        "input_tokens_details": {"cached_tokens": 50_000, "cache_write_tokens": 30_000},
        "output_tokens": 20_000,
    });
    let answer = FakeReply::sse(typed_sse(&[
        json!({"type": "response.completed", "response": {"usage": usage}}),
    ]));
    let t = FakeHttp::new([answer]);
    let reg = over(ProviderRegistry::new(keys(&[("OPENAI_API_KEY", "k")])), &t);
    // A prompt under 272K tokens, so the base price holds: 120K uncached x $8
    // + 50K cached x $0.40 + 30K written x $10 + 20K out x $40, per 1M.
    let expected = 0.96 + 0.02 + 0.30 + 0.80;
    let booked = cost(&reg, "openai:gpt-6.3-astra").await.unwrap();
    assert!((booked - expected).abs() < 1e-9, "{booked} != {expected}");
}

#[tokio::test]
async fn an_anthropic_entry_prices_its_models_over_the_catalog() {
    let t = FakeHttp::new([anthropic_answer("house-model")]);
    let custom = entries(json!({"gateway": {
        "type": "anthropic",
        "baseURL": "https://gw.example",
        "pricing": {"house-model": {"input": 3, "cachedInput": 0.3, "output": 15, "cacheWrite1h": 6}},
    }}));
    let reg = over(ProviderRegistry::new(keys(&[])).with_custom(custom), &t);
    assert_eq!(cost(&reg, "gateway:house-model").await, Some(3.0));
}
