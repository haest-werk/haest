//! Mistral's API as haest talks to it: the `mistral` built-in, a request body
//! its strict schema accepts, and a stream whose `content` is an array of
//! chunks. Asserted on the wire body and the finished message; no network.

use std::collections::HashMap;

use haest_core::{messages::AssistantPart, provider::ModelError};
use serde_json::json;

use super::tests::{finished as chunk, openrouter};
use super::tests_direct::{body_of, final_message};
use crate::{registry::ProviderRegistry, registry::mistral_options, testing::FakeHttp};

fn env() -> HashMap<String, String> {
    HashMap::from([("MISTRAL_API_KEY".to_string(), "k".to_string())])
}

#[test]
fn mistral_resolves_with_its_key_and_names_the_env_var_without_one() {
    let registry = |keys| ProviderRegistry::new(keys).with_http(FakeHttp::new([]));
    assert_eq!(
        registry(env())
            .resolve("mistral:mistral-large-latest")
            .unwrap()
            .provider()
            .id(),
        "mistral"
    );
    assert!(matches!(
        registry(HashMap::new()).resolve("mistral:mistral-large-latest"),
        Err(ModelError::MissingKey { key, .. }) if key == "MISTRAL_API_KEY"
    ));
}

// Mistral's chat request lists no `stream_options` and allows no field it does
// not list. Every other flavor keeps asking for the usage chunk.
#[test]
fn the_mistral_body_has_no_stream_options_and_the_others_still_ask_for_usage() {
    let opts = mistral_options(&env()).unwrap();
    assert_eq!(opts.base_url.as_deref(), Some("https://api.mistral.ai/v1"));
    let body = body_of(&opts, None);
    assert!(body.get("stream_options").is_none(), "{body}");
    assert_eq!(body["stream"], json!(true));
    for other in [openrouter(), crate::CompatOptions::new("local", "k")] {
        assert_eq!(
            body_of(&other, None)["stream_options"],
            json!({"include_usage": true})
        );
    }
}

// A Mistral reasoning model streams `content` as chunks: `thinking` ones hold
// the reasoning, `text` ones the answer. Read only as a string, the answer of
// such a stream was lost whole.
#[tokio::test]
async fn a_content_array_streams_its_text_as_the_answer_and_its_thinking_as_thinking() {
    let msg = final_message(
        mistral_options(&env()).unwrap(),
        &[
            chunk(
                json!({"content": [{"type": "thinking", "thinking": [{"type": "text", "text": "hm "}]}]}),
                None,
            ),
            chunk(
                json!({"content": [
                    {"type": "thinking", "thinking": [{"type": "text", "text": "ok"}]},
                    {"type": "text", "text": "Hel"},
                ]}),
                None,
            ),
            chunk(json!({"content": [{"type": "text", "text": "lo"}]}), Some("stop")),
        ],
    )
    .await;
    let parts: Vec<(&str, &str)> = msg
        .content
        .iter()
        .map(|p| match p {
            AssistantPart::Thinking { thinking, .. } => ("thinking", thinking.as_str()),
            AssistantPart::Text { text } => ("text", text.as_str()),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(parts, [("thinking", "hm ok"), ("text", "Hello")]);
}

#[tokio::test]
async fn a_plain_string_content_still_streams_as_before() {
    let msg = final_message(
        mistral_options(&env()).unwrap(),
        &[
            chunk(json!({"content": "Hi "}), None),
            chunk(json!({"content": "there"}), Some("stop")),
        ],
    )
    .await;
    assert_eq!(msg.text(), "Hi there");
}
