//! `thinking_display = summarized` with no effort, on a model where that
//! shows nothing, is said once at the start (PLAN.md D81).

use std::sync::Arc;

use haest_core::{KeySourceRef, ThinkingDisplay, fs::MemFs, provider::Effort};
use haest_settings::Settings;

use super::hardcoded;
use crate::{BuildOptions, RuntimeInputs, World, build, testkit::Deny, testkit::Recorded};

/// How many warnings a conversation on `model` at `effort` starts with,
/// `thinking_display` summarized, every provider's key at hand.
async fn warnings(model: &str, effort: Option<Effort>) -> usize {
    let settings = Settings {
        model_spec: model.into(),
        effort,
        thinking_display: ThinkingDisplay::Summarized,
        ..hardcoded()
    };
    let every_key = KeySourceRef::new(|_: &str| Some("k".to_string()));
    let world = World::files(Arc::new(MemFs::new()));
    let inputs = RuntimeInputs::new(settings, world).with_keys(every_key);
    let rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    rt.ui().warnings().len()
}

#[tokio::test]
async fn a_summary_that_needs_an_effort_and_has_none_is_said_at_the_start() {
    // Thinking is off on Claude 4.6 until an effort turns it on, and OpenAI
    // gives a summary only with an effort.
    assert_eq!(warnings("anthropic:claude-opus-4-6", None).await, 1);
    assert_eq!(warnings("openai:gpt-5.5", None).await, 1);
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
