//! The model's thinking text, asked for only when the request says so
//! (`thinking_display`): Anthropic's `thinking.display`, sent only for
//! `summarized` (PLAN.md D81).

use haest_core::{
    Provider,
    provider::{Effort, ThinkingDisplay},
};
use serde_json::json;

use super::*;
use crate::testing::request;

/// The `thinking` and `output_config` a request for `model` sends.
fn sent(model: &str, effort: Option<Effort>, display: ThinkingDisplay) -> Value {
    let mut req = request(model).with_thinking_display(display);
    req.effort = effort;
    let body = build_anthropic_params("anthropic", &req);
    json!({"thinking": body["thinking"], "output_config": body["output_config"]})
}

#[test]
fn summarized_asks_for_the_thinking_text_in_both_thinking_modes() {
    let summarized = ThinkingDisplay::Summarized;
    let adaptive = sent("claude-haiku-5-5", Some(Effort::Low), summarized);
    assert_eq!(adaptive["thinking"]["type"], json!("adaptive"));
    assert_eq!(adaptive["thinking"]["display"], json!("summarized"));
    let budget = sent("claude-haiku-4-5", Some(Effort::Low), summarized);
    assert_eq!(budget["thinking"]["type"], json!("enabled"));
    assert_eq!(budget["thinking"]["display"], json!("summarized"));
}

/// The default sends no `display` at all: the request is the one haest
/// sent before the setting, so a server that refuses a field it does not
/// know (an Anthropic-compatible gateway) takes it, and a model whose own
/// default is `summarized` (Claude 4.6 and older) still shows its summary.
#[test]
fn the_default_sends_no_display() {
    let omitted = ThinkingDisplay::default();
    let adaptive = sent("claude-opus-5-5", Some(Effort::High), omitted);
    assert_eq!(adaptive["thinking"], json!({"type": "adaptive"}));
    let budget = sent("claude-haiku-4-5", Some(Effort::Low), omitted);
    assert_eq!(
        budget["thinking"],
        json!({"type": "enabled", "budget_tokens": 2048})
    );
}

/// Claude 5 and later think with no effort set: `summarized` asks for
/// their text and leaves the effort theirs (no `output_config`).
#[test]
fn summarized_with_no_effort_shows_a_model_that_thinks_unasked() {
    let shown = sent("claude-opus-5-5", None, ThinkingDisplay::Summarized);
    assert_eq!(
        shown,
        json!({"thinking": {"type": "adaptive", "display": "summarized"}, "output_config": null})
    );
}

/// A model whose thinking is off until an effort turns it on keeps it off:
/// `summarized` alone never turns thinking on (and spends its tokens).
#[test]
fn summarized_with_no_effort_turns_no_thinking_on() {
    for model in [
        "claude-opus-4-6",
        "claude-sonnet-4-6",
        "claude-haiku-4-5",
        "claude-3-7-sonnet-20250219",
    ] {
        let none = sent(model, None, ThinkingDisplay::Summarized);
        assert_eq!(none["thinking"], Value::Null, "{model}");
    }
}

/// B5: a model that thinks unasked thinks with no `thinking` field, so
/// `off` sends the value that turns it off where the model has one
/// (Anthropic's per-model table): `disabled`, or `between_tools` (no
/// up-front thinking) on Sonnet 5.5, never with a `display` (a 400 with
/// either). A model whose thinking cannot be turned off refuses both, so
/// it gets nothing; one that thinks only when asked gets nothing too.
#[test]
fn reasoning_off_turns_thinking_off_where_the_model_can() {
    let off = |model| {
        let thinking = sent(model, Some(Effort::Off), ThinkingDisplay::Summarized);
        assert_eq!(thinking["output_config"], Value::Null, "{model}");
        thinking["thinking"].clone()
    };
    for model in ["claude-haiku-5-5", "claude-opus-5", "claude-sonnet-5"] {
        assert_eq!(off(model), json!({"type": "disabled"}), "{model}");
    }
    assert_eq!(off("claude-sonnet-5-5"), json!({"type": "between_tools"}));
    for model in [
        "claude-opus-5-5",
        "claude-fable-5-2",
        "claude-mythos-5",
        "claude-mythos-preview",
        "claude-opus-4-6",
        "claude-haiku-4-5",
    ] {
        assert_eq!(off(model), Value::Null, "{model}");
    }
}

/// B5's other half: where `off` has nothing to send (the model's thinking
/// cannot be turned off), the provider says reasoning is mandatory, by the
/// model id it sends, so haest-core sends the cheapest level instead and
/// tells the human. A model that thinks only when asked is neither.
#[test]
fn reasoning_is_mandatory_exactly_where_off_has_nothing_to_send() {
    let provider = AnthropicProvider::new(
        AnthropicOptions::new("gateway", "k"),
        haest_http::HttpClientRef::default(),
    );
    let mandatory = |model| Provider::reasoning_mandatory(&provider, model);
    for model in [
        "claude-opus-5-5",
        "claude-fable-5-2",
        "claude-mythos-5",
        "claude-mythos-preview",
        "anthropic.claude-opus-5-5-v1:0",
        "claude-opus-6",
    ] {
        assert!(mandatory(model), "{model}");
    }
    for model in [
        "claude-haiku-5-5",
        "claude-opus-5",
        "claude-sonnet-5",
        "claude-sonnet-5-5",
        "claude-opus-4-6",
        "claude-haiku-4-5",
        "gpt-5.5",
    ] {
        assert!(!mandatory(model), "{model}");
    }
}

#[test]
fn claude_5_and_later_think_unasked() {
    for model in [
        "claude-opus-5-5",
        "claude-sonnet-5",
        "claude-haiku-5-5",
        "claude-fable-5-2",
        "claude-mythos-preview",
        "anthropic.claude-opus-5-5-v1:0",
        "claude-opus-10",
    ] {
        assert!(thinks_unasked(model), "{model}");
    }
    for model in [
        "claude-opus-4-8",
        "claude-opus-4-6",
        "claude-sonnet-4-20250514",
        "claude-haiku-4-5",
        "claude-3-7-sonnet-20250219",
        "claude",
        "gpt-5.5",
    ] {
        assert!(!thinks_unasked(model), "{model}");
    }
}

/// A host warns that starts `summarized` with no effort where that shows
/// nothing: a model that thinks only when an effort turns it on.
#[test]
fn a_summary_needs_an_effort_where_the_model_thinks_only_when_asked() {
    let provider = AnthropicProvider::new(
        AnthropicOptions::new("anthropic", "k"),
        haest_http::HttpClientRef::default(),
    );
    assert!(provider.summary_needs_effort("claude-opus-4-6"));
    assert!(provider.summary_needs_effort("claude-haiku-4-5"));
    assert!(!provider.summary_needs_effort("claude-opus-5-5"));
}
