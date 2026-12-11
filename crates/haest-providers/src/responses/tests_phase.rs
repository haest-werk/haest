//! A message item's `phase`: read off the stream onto the text part, and
//! sent back in history.

use haest_core::{
    messages::{AssistantMessage, AssistantPart, Message, StopReason, TextPhase, ToolCall},
    provider::ProviderRequest,
};
use serde_json::{Map, Value, json};

use super::{convert::to_responses_input, *};
use crate::testing::{FakeHttp, FakeReply, collect, request, typed_sse};

/// `text` marked `phase`.
fn phased(text: &str, phase: TextPhase) -> AssistantPart {
    let mut part = AssistantPart::text(text);
    if let AssistantPart::Text { phase: p, .. } = &mut part {
        *p = Some(phase);
    }
    part
}

fn call(id: &str) -> AssistantPart {
    AssistantPart::ToolCall(ToolCall {
        id: id.into(),
        name: "Bash".into(),
        input: Map::new(),
    })
}

async fn fold(model: &str, events: &[Value]) -> AssistantMessage {
    let t = FakeHttp::new([FakeReply::sse(typed_sse(events))]);
    let opts = ResponsesOptions::new("go", "k");
    collect(ResponsesProvider::new(opts, t.clone()).stream(request(model)))
        .await
        .1
}

/// A message item, its `phase` as `added` and `done` carry it.
fn message(index: u64, text: &str, added: Option<&str>, done: Option<&str>) -> Vec<Value> {
    let item = |phase: Option<&str>, content: Value| {
        let mut item = json!({"type": "message", "role": "assistant", "content": content});
        if let Some(phase) = phase {
            item["phase"] = json!(phase);
        }
        item
    };
    let done_content = json!([{"type": "output_text", "text": text}]);
    vec![
        json!({"type": "response.output_item.added", "output_index": index, "item": item(added, json!([]))}),
        json!({"type": "response.output_text.delta", "output_index": index, "delta": text}),
        json!({"type": "response.output_item.done", "output_index": index, "item": item(done, done_content)}),
    ]
}

fn completed() -> Value {
    json!({"type": "response.completed", "response": {"usage": {"input_tokens": 1, "output_tokens": 1}}})
}

/// What Muse Ember streamed in the live probe: a commentary note, then a
/// call. The note keeps its phase; the answer is no bare note (it calls).
#[tokio::test]
async fn a_commentary_note_before_a_call_keeps_its_phase() {
    let mut events = message(
        0,
        "Listing your directory.",
        Some("commentary"),
        Some("commentary"),
    );
    events.extend([
        json!({"type": "response.output_item.added", "output_index": 1,
            "item": {"type": "function_call", "call_id": "call_1", "name": "Bash", "arguments": ""}}),
        json!({"type": "response.output_item.done", "output_index": 1,
            "item": {"type": "function_call", "call_id": "call_1", "name": "Bash", "arguments": "{}"}}),
        completed(),
    ]);
    let msg = fold("muse-ember-1.1-free", &events).await;
    assert_eq!(
        msg.content,
        [
            phased("Listing your directory.", TextPhase::Commentary),
            call("call_1")
        ]
    );
    assert_eq!(msg.stop_reason, StopReason::ToolUse);
    assert!(!msg.is_commentary_only());
}

/// A note that ends the call with nothing after it is a bare progress note;
/// a phase only the final item carries still counts.
#[tokio::test]
async fn a_lone_commentary_note_is_commentary_only() {
    let mut events = message(0, "Now I'll run the tests.", None, Some("commentary"));
    events.push(completed());
    let msg = fold("muse-ember-1.1-free", &events).await;
    assert_eq!(
        msg.content,
        [phased("Now I'll run the tests.", TextPhase::Commentary)]
    );
    assert!(msg.is_commentary_only());
}

/// The final item's phase wins over the one the item started with; no
/// phase, or a word haest does not know, is none.
#[tokio::test]
async fn the_final_phase_wins_and_an_unknown_or_absent_one_is_none() {
    let mut events = message(0, "Done.", Some("commentary"), Some("final_answer"));
    events.extend(message(1, "plain", None, None));
    events.extend(message(
        2,
        "later",
        Some("partial_answer"),
        Some("partial_answer"),
    ));
    events.push(completed());
    let msg = fold("gpt-5.5", &events).await;
    assert_eq!(
        msg.content,
        [
            phased("Done.", TextPhase::FinalAnswer),
            AssistantPart::text("plain"),
            AssistantPart::text("later"),
        ]
    );
}

/// An answer of `parts` from the provider `go`.
fn answer(parts: Vec<AssistantPart>) -> Message {
    let mut m = AssistantMessage::start("go", "m");
    m.content = parts;
    Message::Assistant(m)
}

/// The `phase` of each assistant text item `messages` send to `model`.
fn sent_phases(messages: &[Message], provider: &str, model: &str) -> Vec<Option<String>> {
    to_responses_input(messages, provider, model)
        .iter()
        .filter(|item| item["role"] == "assistant")
        .map(|item| item.get("phase").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

/// A text's phase goes back in history on its assistant item; a text with
/// none sends none. The item keeps its shape otherwise.
#[test]
fn a_text_phase_is_sent_back_and_no_phase_sends_none() {
    let history = [answer(vec![
        phased("Looking.", TextPhase::Commentary),
        AssistantPart::text("plain"),
        phased("Done.", TextPhase::FinalAnswer),
    ])];
    assert_eq!(
        Value::Array(to_responses_input(&history, "openai", "gpt-5.5")),
        json!([
            {"role": "assistant", "content": "Looking.", "phase": "commentary"},
            {"role": "assistant", "content": "plain"},
            {"role": "assistant", "content": "Done.", "phase": "final_answer"},
        ])
    );
}

/// Muse models refuse a commentary item replayed while a call of the same
/// answer waits for its output (OpenCode's `rejectsPendingCommentary`): a
/// commentary text after a call goes without its phase there. Text before
/// the call, a final answer after it, and every other model keep theirs.
#[test]
fn a_muse_model_gets_no_commentary_phase_after_a_call_of_the_same_answer() {
    let note = |t: &str| phased(t, TextPhase::Commentary);
    let history = [
        answer(vec![
            note("before"),
            call("c1"),
            note("after"),
            phased("end", TextPhase::FinalAnswer),
        ]),
        answer(vec![note("next answer")]),
    ];
    let c = || Some("commentary".to_owned());
    let f = Some("final_answer".to_owned());
    let all = vec![c(), c(), f.clone(), c()];
    let muse = vec![c(), None, f, c()];
    assert_eq!(sent_phases(&history, "go", "gpt-5.5"), all);
    assert_eq!(sent_phases(&history, "go", "muse-ember-1.1-free"), muse);
    assert_eq!(sent_phases(&history, "go", "meta/Muse-Spark"), muse);
    assert_eq!(sent_phases(&history, "meta", "some-model"), muse);
    assert_eq!(sent_phases(&history, "go", "amuse-1"), all);
}

/// The whole body a Muse model gets carries the rule: its model id is the
/// request's.
#[test]
fn the_request_body_applies_the_muse_rule_for_its_model() {
    let history = vec![answer(vec![
        call("c1"),
        phased("after", TextPhase::Commentary),
    ])];
    let body = |model: &str| {
        let req = ProviderRequest::new(model, history.clone());
        build_responses_body(&ResponsesOptions::new("go", "k"), &req)
    };
    let text_item = |body: Value| body["input"][1].clone();
    assert_eq!(text_item(body("muse-ember-1.1-free")).get("phase"), None);
    assert_eq!(text_item(body("gpt-5.5"))["phase"], "commentary");
}
