//! The model's thinking text, asked for only when the request says so
//! (`thinking_display`): Anthropic's `thinking.display`.

use haest_core::provider::{Effort, ThinkingDisplay};
use serde_json::json;

use super::*;
use crate::testing::request;

fn thinking(model: &str, effort: Option<Effort>, display: ThinkingDisplay) -> Value {
    let mut req = request(model).with_thinking_display(display);
    req.effort = effort;
    build_anthropic_params("anthropic", &req)["thinking"].clone()
}

#[test]
fn summarized_asks_for_the_thinking_text_in_both_thinking_modes() {
    let adaptive = thinking(
        "claude-haiku-5-5",
        Some(Effort::Low),
        ThinkingDisplay::Summarized,
    );
    assert_eq!(adaptive["type"], json!("adaptive"));
    assert_eq!(adaptive["display"], json!("summarized"));
    let budget = thinking(
        "claude-haiku-4-5",
        Some(Effort::Low),
        ThinkingDisplay::Summarized,
    );
    assert_eq!(budget["type"], json!("enabled"));
    assert_eq!(budget["display"], json!("summarized"));
}

/// Every Claude model in the catalog takes `display`, and `omitted` is
/// already their default, so it is said out loud: the request means the same
/// on a model whose own default is `summarized`.
#[test]
fn the_default_asks_for_no_thinking_text() {
    let default = thinking(
        "claude-opus-5-5",
        Some(Effort::High),
        ThinkingDisplay::default(),
    );
    assert_eq!(default["display"], json!("omitted"));
}

/// No effort, or `off`: no thinking is asked for, so neither is its text.
#[test]
fn no_thinking_asks_for_no_text() {
    for effort in [None, Some(Effort::Off)] {
        let none = thinking("claude-opus-5-5", effort, ThinkingDisplay::Summarized);
        assert_eq!(none, Value::Null, "{effort:?}");
    }
}
