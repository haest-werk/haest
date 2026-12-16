//! Several user messages in a row, in all three wire formats (T177, D105):
//! a turn reads each sender's input as its own message, so the history
//! holds user messages in a row. A format whose servers refuse that sends
//! them as one.

use haest_core::{
    cache::{CachePlan, CacheTtl},
    messages::{MediaKind, MediaPart, Message, ToolResultMessage, UserMessage},
};
use serde_json::{Value, json};

use crate::{
    anthropic::to_anthropic_messages,
    compat::{CompatFlavor, to_chat_messages},
    responses::convert::to_responses_input,
};

fn img() -> MediaPart {
    MediaPart {
        kind: MediaKind::Image,
        media_type: "image/png".into(),
        data: "AAAA".into(),
        name: "a.png".into(),
    }
}

fn roles(out: &[Value]) -> Vec<&str> {
    out.iter().map(|m| m["role"].as_str().unwrap()).collect()
}

fn chat(messages: &[Message], flavor: CompatFlavor, cache: impl Into<CachePlan>) -> Vec<Value> {
    to_chat_messages("sys", messages, flavor, "m", cache, "p")
}

/// A held notice, haest's note on it, and the human's message (the note is
/// a user message as any other on the wire).
fn three_senders() -> Vec<Message> {
    vec![
        Message::user("<task-notification>job b1 exited</task-notification>"),
        Message::user("[haest guard] held for you"),
        Message::user("what happened?"),
    ]
}

// Anthropic's roles alternate: user messages in a row are one turn, a
// text block each.
#[test]
fn anthropic_sends_user_messages_in_a_row_as_one_turn_a_block_each() {
    let out = to_anthropic_messages(&three_senders(), "anthropic", CacheTtl::FiveMinutes, false);
    assert_eq!(roles(&out), ["user"]);
    let texts: Vec<_> = out[0]["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        texts,
        [
            "<task-notification>job b1 exited</task-notification>",
            "[haest guard] held for you",
            "what happened?"
        ]
    );
}

// Mistral refuses two user messages in a row, and so does a server whose
// chat template wants the roles to alternate: every Chat Completions
// flavor sends them as one. Mistral and a generic server get two texts
// joined by a blank line (a server that takes only string content still
// takes it).
#[test]
fn chat_completions_sends_user_messages_in_a_row_as_one_in_every_flavor() {
    for flavor in [CompatFlavor::Mistral, CompatFlavor::Generic] {
        let out = chat(&three_senders(), flavor, CachePlan::none());
        assert_eq!(roles(&out), ["system", "user"], "{flavor:?}");
        assert_eq!(
            out[1]["content"],
            json!(
                "<task-notification>job b1 exited</task-notification>\n\n\
                 [haest guard] held for you\n\nwhat happened?"
            ),
            "{flavor:?}"
        );
    }
}

// OpenRouter gets them as one list of parts, a text part each: a cache
// breakpoint on a text then stays on that text as messages are added
// after it, where a joined string would move it into a longer block and
// miss the cache.
#[test]
fn openrouter_sends_user_messages_in_a_row_as_one_list_of_text_parts() {
    let out = chat(
        &three_senders(),
        CompatFlavor::OpenRouter,
        CachePlan::none(),
    );
    assert_eq!(roles(&out), ["system", "user"]);
    assert_eq!(
        out[1]["content"],
        json!([
            {"type": "text", "text": "<task-notification>job b1 exited</task-notification>"},
            {"type": "text", "text": "[haest guard] held for you"},
            {"type": "text", "text": "what happened?"},
        ])
    );
}

// Media on either keeps every part: one list, each text a text part, in
// order.
#[test]
fn chat_completions_user_messages_in_a_row_with_media_are_one_list_of_parts() {
    let out = chat(
        &[
            Message::user("first"),
            Message::User(UserMessage::new("second").with_media(vec![img()])),
            Message::user("third"),
        ],
        CompatFlavor::OpenRouter,
        CachePlan::none(),
    );
    assert_eq!(roles(&out), ["system", "user"]);
    assert_eq!(
        out[1]["content"],
        json!([
            {"type": "text", "text": "first"},
            {"type": "text", "text": "second"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}},
            {"type": "text", "text": "third"},
        ])
    );
}

// A tool run's media rides a user message after the run; input steered in
// after it is added to that one, never a second user message.
#[test]
fn chat_completions_input_after_a_tool_runs_media_joins_its_user_message() {
    let tool = Message::Tool(ToolResultMessage {
        tool_call_id: "t1".into(),
        tool_name: "Read".into(),
        content: "one".into(),
        is_error: false,
        media: vec![img()],
    });
    let out = chat(
        &[tool, Message::user("also this")],
        CompatFlavor::Mistral,
        CachePlan::none(),
    );
    assert_eq!(roles(&out), ["system", "tool", "user"]);
    let texts: Vec<_> = out[2]["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["type"].as_str().unwrap())
        .collect();
    assert_eq!(texts, ["text", "image_url", "text"]);
    assert_eq!(out[2]["content"][2]["text"], json!("also this"));
}

// A breakpoint the cache policy put on a message sent as part of another
// still lands: on the message it joined.
#[test]
fn a_breakpoint_on_a_joined_user_message_lands_on_the_one_it_joined() {
    let out = to_chat_messages(
        "sys",
        &three_senders(),
        CompatFlavor::OpenRouter,
        "anthropic/claude-sonnet-5",
        CachePlan::none().with_message(1, CacheTtl::FiveMinutes),
        "openrouter",
    );
    assert_eq!(roles(&out), ["system", "user"]);
    let parts = out[1]["content"].as_array().unwrap();
    assert_eq!(
        parts.last().unwrap()["cache_control"],
        json!({"type": "ephemeral"})
    );
}

// The Responses API takes user items in a row: each stays its own.
#[test]
fn responses_keeps_each_user_message_its_own_item() {
    let out = to_responses_input(&three_senders(), "openai", "gpt-5.5");
    assert_eq!(roles(&out), ["user", "user", "user"]);
    assert_eq!(out[2]["content"], json!("what happened?"));
}
