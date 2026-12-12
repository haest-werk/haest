//! `thinking_display = summarized` with no effort, on a model where that
//! shows nothing, is said once at the start (PLAN.md D81). `effort = off`
//! on a model whose thinking cannot be turned off sends its cheapest level
//! instead, and says so once (B5).

use std::sync::Arc;

use haest_core::{KeySourceRef, LoopEvent, ThinkingDisplay, fs::MemFs, provider::Effort};
use haest_providers::{
    CustomProviderConfig, CustomProviders,
    testing::{FakeHttp, FakeReply, typed_sse},
};
use haest_settings::Settings;
use serde_json::{Value, json};

use super::hardcoded;
use crate::{BuildOptions, RuntimeInputs, World, build, testkit::Deny, testkit::Recorded};

/// How many warnings a conversation on `model` at `effort` starts with,
/// `thinking_display` summarized, every provider's key at hand, the
/// summary warning as the host says (`asked`).
async fn warnings_if(asked: bool, model: &str, effort: Option<Effort>) -> usize {
    let settings = Settings {
        model_spec: model.into(),
        effort,
        thinking_display: ThinkingDisplay::Summarized,
        ..hardcoded()
    };
    let every_key = KeySourceRef::new(|_: &str| Some("k".to_string()));
    let world = World::files(Arc::new(MemFs::new()));
    let inputs = RuntimeInputs::new(settings, world)
        .with_keys(every_key)
        .with_thinking_summary_warning(asked);
    let rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    rt.ui().warnings().len()
}

/// [`warnings_if`] with the warning on, as a host that says nothing has it.
async fn warnings(model: &str, effort: Option<Effort>) -> usize {
    warnings_if(true, model, effort).await
}

#[tokio::test]
async fn a_summary_that_needs_an_effort_and_has_none_is_said_at_the_start() {
    // Thinking is off on Claude 4.6 until an effort turns it on, and OpenAI
    // gives a summary only with an effort.
    assert_eq!(warnings("anthropic:claude-opus-4-6", None).await, 1);
    assert_eq!(warnings("openai:gpt-5.5", None).await, 1);
}

/// A host whose human did not ask for the summary by name (it came with a
/// built-in profile, D89) turns the warning off: no start says it.
#[tokio::test]
async fn a_summary_nobody_asked_for_by_name_is_not_warned_about() {
    for model in ["anthropic:claude-opus-4-6", "openai:gpt-5.5"] {
        assert_eq!(warnings_if(false, model, None).await, 0, "{model}");
    }
}

#[tokio::test]
async fn a_summary_that_will_show_is_not_warned_about() {
    // Claude 5 thinks unasked: its summary shows with no effort.
    assert_eq!(warnings("anthropic:claude-opus-5-5", None).await, 0);
    let high = Some(Effort::High);
    assert_eq!(warnings("anthropic:claude-opus-4-6", high).await, 0);
    assert_eq!(warnings("openai:gpt-5.5", high).await, 0);
    // OpenRouter sends the thinking text unasked.
    assert_eq!(
        warnings("openrouter:anthropic/claude-opus-4.6", None).await,
        0
    );
}

/// Anthropic's stream of the answer "ok".
fn answered() -> FakeReply {
    FakeReply::sse(typed_sse(&[
        json!({"type": "message_start", "message": {"model": "claude", "usage": {"input_tokens": 10}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "ok"}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 1}}),
        json!({"type": "message_stop"}),
    ]))
}

/// A providers.json entry `gateway` that speaks the Messages API.
fn gateway() -> CustomProviders {
    CustomProviders::new().with_entry(
        "gateway",
        CustomProviderConfig::anthropic("https://llm-gateway.example.com"),
    )
}

/// What two turns at `effort = off` on `spec` send over the wire (each
/// request's `thinking` and `output_config`), and how many lines the human
/// heard: the provider is the one `spec` resolves to, with `providers` as
/// providers.json, and only the HTTP client is a fake. Each turn ends on a
/// text reply and gets the quiet nudge: two requests a turn.
async fn off_on(spec: &str, providers: CustomProviders) -> (Vec<Value>, usize) {
    let http = FakeHttp::new([answered(), answered(), answered(), answered()]);
    let settings = Settings {
        model_spec: spec.into(),
        effort: Some(Effort::Off),
        ..hardcoded()
    };
    let key = |name: &str| (name == "ANTHROPIC_API_KEY").then(|| "k".to_string());
    let inputs = RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
        .with_keys(key)
        .with_providers(providers)
        .with_http(http.clone());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    let before = rt.ui().infos().len();
    for input in ["first", "second"] {
        let outcome = rt.human_turn(input, &mut |_: LoopEvent| {}).await;
        assert_eq!(outcome.error, None, "{spec}: {outcome:?}");
    }
    let sent = (http.requests().iter())
        .map(|r| r.json_body())
        .map(|b| json!({"thinking": b["thinking"], "output_config": b["output_config"]}))
        .collect();
    (sent, rt.ui().infos().len() - before)
}

/// B5: Claude Opus 5.5, Fable and Mythos think whatever a request says,
/// and answer Anthropic's `disabled` with a 400, so `off` there sent
/// nothing and the model thought at its default with no word to the human.
/// The Anthropic provider knows them by the model name it sends, with or
/// without a catalog row and through a gateway alike: `off` sends `low`,
/// and the human hears that once, not every turn.
#[tokio::test]
async fn effort_off_on_a_claude_model_that_cannot_stop_thinking_sends_low_and_says_so_once() {
    let low = json!({"thinking": {"type": "adaptive"}, "output_config": {"effort": "low"}});
    let mut wrong = Vec::new();
    for (spec, providers) in [
        ("anthropic:claude-opus-5-5", CustomProviders::new()),
        ("anthropic:claude-mythos-5", CustomProviders::new()),
        ("anthropic:claude-mythos-preview", CustomProviders::new()),
        ("gateway:claude-opus-5-5", gateway()),
    ] {
        let (sent, told) = off_on(spec, providers).await;
        if sent != vec![low.clone(); 4] || told != 1 {
            wrong.push(format!("{spec}: sent {sent:?}, told {told} time(s)"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The Claude models whose thinking `disabled` turns off still get it,
/// with no effort and no word to the human, directly and through a gateway.
#[tokio::test]
async fn effort_off_still_turns_thinking_off_where_the_model_can() {
    let off = json!({"thinking": {"type": "disabled"}, "output_config": null});
    let mut wrong = Vec::new();
    for (spec, providers) in [
        ("anthropic:claude-haiku-5-5", CustomProviders::new()),
        ("anthropic:claude-opus-5", CustomProviders::new()),
        ("anthropic:claude-sonnet-5", CustomProviders::new()),
        ("gateway:claude-haiku-5-5", gateway()),
    ] {
        let (sent, told) = off_on(spec, providers).await;
        if sent != vec![off.clone(); 4] || told != 0 {
            wrong.push(format!("{spec}: sent {sent:?}, told {told} time(s)"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The setting's cap goes out; with none (or 0) a model the catalog gives a
/// cap gets its own (Claude Code's 128K for Claude 5.5, T147), and one it
/// gives none the Messages API's default, 32K.
#[tokio::test]
async fn max_output_tokens_reaches_the_wire_and_zero_or_none_keeps_the_models_default() {
    let (known, unknown) = ("anthropic:claude-haiku-5-5", "anthropic:no-such-model-1");
    for (spec, setting, expected) in [
        (known, Some(2048), 2048),
        (known, Some(200_000), 200_000),
        (known, None, 128_000),
        (known, Some(0), 128_000),
        (unknown, Some(2048), 2048),
        (unknown, None, 32_000),
        (unknown, Some(0), 32_000),
    ] {
        // The turn's answer, then the reply to its quiet nudge.
        let http = FakeHttp::new([answered(), answered()]);
        let mut settings = Settings {
            model_spec: spec.into(),
            ..hardcoded()
        };
        settings.caps.max_output_tokens = setting;
        let key = |name: &str| (name == "ANTHROPIC_API_KEY").then(|| "k".to_string());
        let inputs = RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
            .with_keys(key)
            .with_http(http.clone());
        let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
            .await
            .unwrap();
        let outcome = rt.human_turn("hi", &mut |_: LoopEvent| {}).await;
        assert_eq!(outcome.error, None, "{spec} {setting:?}: {outcome:?}");
        assert_eq!(
            http.last_body()["max_tokens"],
            expected,
            "{spec} setting={setting:?}"
        );
    }
}
