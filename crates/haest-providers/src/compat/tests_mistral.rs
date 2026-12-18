//! Mistral's API as haest talks to it: the `mistral` built-in, a request body
//! its strict schema accepts, and a stream whose `content` is an array of
//! chunks. Asserted on the wire body and the finished message; no network.

use std::collections::HashMap;

use haest_core::{
    messages::{AssistantMessage, AssistantPart, MediaKind, MediaPart, Message, UserMessage},
    provider::ModelError,
};
use serde_json::{Value, json};

use super::tests::{finished as chunk, openrouter, run_body};
use super::tests_direct::{body_of, final_message};
use super::{CompatFlavor, CompatOptions, build_compat_body};
use crate::{
    registry::{CustomProviderConfig, ProviderRegistry, mistral_options},
    testing::{FakeHttp, chat_sse, request_with},
};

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

// Mistral's reply carries no cost, so the built-in hands the catalog's prices
// to the provider; without them a run on a `mistral:` row books $0.
#[test]
fn the_mistral_built_in_carries_the_catalogs_prices() {
    let opts = mistral_options(&env()).unwrap();
    let flash = opts
        .pricing
        .get("mistral-5-flash")
        .expect("Flash is priced");
    assert_eq!(flash.input, 0.21);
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
            AssistantPart::Text { text, .. } => ("text", text.as_str()),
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

fn body_for(opts: &CompatOptions, messages: Vec<Message>) -> Value {
    build_compat_body(opts, &request_with("m", messages))
}

fn attachment(kind: MediaKind, media_type: &str) -> MediaPart {
    MediaPart {
        kind,
        media_type: media_type.into(),
        data: "AAAA".into(),
        name: "a".into(),
    }
}

// Mistral's `file`, `input_audio` and video chunks are not the OpenAI shapes,
// so one in the history made every later request a 422. Only images go as is.
#[test]
fn mistral_gets_images_as_images_and_everything_else_as_a_note() {
    let user = Message::User(UserMessage::new("see").with_media(vec![
        attachment(MediaKind::Image, "image/png"),
        attachment(MediaKind::File, "application/pdf"),
        attachment(MediaKind::Audio, "audio/wav"),
        attachment(MediaKind::Video, "video/mp4"),
    ]));
    let body = body_for(&mistral_options(&env()).unwrap(), vec![user.clone()]);
    let types: Vec<&str> = body["messages"][1]["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["text", "image_url", "text", "text", "text"]);
    let other = body_for(&CompatOptions::new("local", "k"), vec![user]);
    assert_eq!(other["messages"][1]["content"][2]["type"], json!("file"));
}

// A turn cut off while it was still thinking is stored as a thinking part and
// nothing else. Sent as an assistant message with no content and no tool
// calls, Mistral refuses it.
#[test]
fn an_assistant_message_of_thinking_alone_is_left_out_of_the_body() {
    let mut cut_off = AssistantMessage::start("mistral", "m");
    cut_off.content.push(AssistantPart::Thinking {
        thinking: "hm".into(),
        signature: None,
        redacted: None,
    });
    let body = body_for(
        &mistral_options(&env()).unwrap(),
        vec![
            Message::user("a"),
            Message::Assistant(cut_off),
            Message::user("b"),
        ],
    );
    let roles: Vec<&str> = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["role"].as_str().unwrap())
        .collect();
    // The two user messages it leaves in a row go as one: Mistral refuses
    // two in a row too.
    assert_eq!(roles, ["system", "user"]);
    assert_eq!(body["messages"][1]["content"], json!("a\n\nb"));
}

// Mistral lists `error` among a streamed choice's finish reasons: the answer
// it could not finish. That is a failed turn, not a finished one.
#[tokio::test]
async fn a_finish_reason_of_error_ends_the_turn_as_an_error() {
    let (_, msg) = run_body(
        mistral_options(&env()).unwrap(),
        request_with("m", vec![Message::user("hi")]),
        chat_sse(&[
            chunk(json!({"content": "half"}), None),
            chunk(json!({}), Some("error")),
        ]),
    )
    .await;
    assert_eq!(msg.stop_reason, haest_core::messages::StopReason::Error);
    assert_eq!(msg.text(), "half");
}

// The other kinds of chunk a Mistral `content` array may hold, and a null
// content, add nothing and break nothing.
#[tokio::test]
async fn content_chunks_that_are_not_text_or_thinking_are_skipped() {
    let msg = final_message(
        mistral_options(&env()).unwrap(),
        &[
            chunk(json!({"content": null}), None),
            chunk(
                json!({"content": [
                    {"type": "reference", "reference_ids": [1]},
                    {"type": "text", "text": ""},
                    {"type": "thinking", "thinking": [{"type": "tool_reference", "tool": "t"}]},
                    {"type": "text", "text": "ok"},
                ]}),
                Some("stop"),
            ),
        ],
    )
    .await;
    assert_eq!(msg.text(), "ok");
    assert_eq!(msg.content.len(), 1);
}

// A providers.json entry pointing at Mistral's host sends what the built-in
// sends: the same strict request schema answers it.
#[test]
fn a_providers_json_entry_under_mistral_ai_gets_the_mistral_body() {
    let entry = |url: &str| {
        serde_json::from_value::<CustomProviderConfig>(json!({"baseURL": url, "apiKey": "k"}))
            .unwrap()
    };
    let flavor = |url: &str| entry(url).compat_options("m", &env()).flavor;
    assert_eq!(flavor("https://api.mistral.ai/v1"), CompatFlavor::Mistral);
    assert_eq!(
        flavor("https://api.mistral.ai.evil.example/v1"),
        CompatFlavor::Generic
    );
    assert_eq!(flavor("http://localhost:1234/v1"), CompatFlavor::Generic);
}
