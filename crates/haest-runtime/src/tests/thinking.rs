//! `thinking_display = summarized` with no effort, on a model where that
//! shows nothing, is said once at the start (PLAN.md D81). `effort = off`
//! on a model whose thinking cannot be turned off sends its cheapest level
//! instead, and says so once (B5).

use std::sync::Arc;

use haest_core::{
    KeySourceRef, LoopEvent, ThinkingDisplay,
    fs::MemFs,
    provider::Effort,
    testing::{ScriptedProvider, text_answer},
};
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

/// B5: Claude Opus 5.5 (and Fable) think whatever a request says, and
/// answer Anthropic's `disabled` with a 400, so `off` there sent nothing
/// and the model thought at its default with no word to the human. Its
/// catalog row now says reasoning is mandatory: `off` sends the cheapest
/// level it takes, and the human hears that once, not every turn.
#[tokio::test]
async fn effort_off_on_a_claude_model_that_cannot_stop_thinking_sends_low_and_says_so_once() {
    let model = ScriptedProvider::new([text_answer("one"), text_answer("two")]);
    let settings = Settings {
        model_spec: "anthropic:claude-opus-5-5".into(),
        effort: Some(Effort::Off),
        ..hardcoded()
    };
    let inputs = RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
        .with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    let before = rt.ui().infos().len();
    for input in ["first", "second"] {
        let outcome = rt.human_turn(input, &mut |_: LoopEvent| {}).await;
        assert_eq!(outcome.error, None, "{outcome:?}");
    }
    let sent: Vec<_> = model.requests().iter().map(|r| r.effort).collect();
    assert_eq!(sent, [Some(Effort::Low), Some(Effort::Low)]);
    assert_eq!(rt.ui().infos().len() - before, 1, "said once");
}
