//! A message item's `phase`: read off the stream onto the text part, and
//! sent back in history.

use haest_core::{
    messages::{AssistantMessage, AssistantPart, Message, StopReason, TextPhase, ToolCall},
    provider::ProviderRequest,
};
use serde_json::{Map, Value, json};

use super::{convert::to_responses_input, *};
use crate::testing::{FakeHttp, FakeReply, collect, request, typed_sse};

const NOTE: Option<TextPhase> = Some(TextPhase::Commentary);
const FINAL: Option<TextPhase> = Some(TextPhase::FinalAnswer);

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

/// A message item streamed at `index`, its `phase` key as its start
/// (`added`) and its final form (`done`) carry it: None = no `phase` key.
fn message(index: u64, text: &str, added: Option<Value>, done: Option<Value>) -> Vec<Value> {
    let item = |phase: Option<Value>, content: Value| {
        let mut item = json!({"type": "message", "role": "assistant", "content": content});
        if let Some(phase) = phase {
            item["phase"] = phase;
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

/// The texts of `events`' answer, each with its phase.
async fn folded_phases(mut events: Vec<Value>) -> Vec<(String, Option<TextPhase>)> {
    events.push(completed());
    let msg = fold("gpt-5.5", &events).await;
    msg.content
        .into_iter()
        .filter_map(|p| match p {
            AssistantPart::Text { text, phase, .. } => Some((text, phase)),
            _ => None,
        })
        .collect()
}

/// What Muse Ember streamed in the live probe: a commentary note, then a
/// call. The note keeps its phase.
#[tokio::test]
async fn a_commentary_note_before_a_call_keeps_its_phase() {
    let note = json!("commentary");
    let mut events = message(0, "Listing.", Some(note.clone()), Some(note));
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
            AssistantPart::text_with_phase("Listing.", NOTE),
            call("call_1")
        ]
    );
    assert_eq!(msg.stop_reason, StopReason::ToolUse);
}

/// The final form's phase wins over the start's, and one only the final
/// form says counts; an item that never says one has none, and neither
/// does one that only says a word haest does not know.
#[tokio::test]
async fn the_final_forms_phase_wins_and_one_never_said_is_none() {
    let mut events = message(
        0,
        "a",
        Some(json!("commentary")),
        Some(json!("final_answer")),
    );
    events.extend(message(1, "b", None, Some(json!("commentary"))));
    events.extend(message(2, "c", None, None));
    let word = json!("a_phase_from_the_future");
    events.extend(message(3, "d", Some(word.clone()), Some(word)));
    let phases = folded_phases(events).await;
    let want = [("a", FINAL), ("b", NOTE), ("c", None), ("d", None)];
    assert_eq!(phases, want.map(|(t, p)| (t.to_owned(), p)));
}

/// As OpenCode's `messagePhase` reads it: a final form that says a word
/// haest does not know says nothing, so the start's phase stands; one that
/// says `null` clears it.
#[tokio::test]
async fn an_unknown_final_word_leaves_the_phase_and_a_null_clears_it() {
    let note = || Some(json!("commentary"));
    let mut events = message(0, "a", note(), Some(json!("a_phase_from_the_future")));
    events.extend(message(1, "b", note(), Some(Value::Null)));
    let phases = folded_phases(events).await;
    assert_eq!(phases, [("a".to_owned(), NOTE), ("b".to_owned(), None)]);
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

fn said(phase: &str) -> Option<String> {
    Some(phase.to_owned())
}

/// A stored phase goes back as it is, on the text's item, even where its
/// place in the answer would say otherwise.
#[test]
fn a_stored_phase_is_sent_back_as_it_is() {
    let history = [
        answer(vec![AssistantPart::text_with_phase("Looking.", NOTE)]),
        answer(vec![
            AssistantPart::text_with_phase("Done.", FINAL),
            call("c1"),
        ]),
    ];
    assert_eq!(
        Value::Array(to_responses_input(&history, "openai", "gpt-5.5")),
        json!([
            {"role": "assistant", "content": "Looking.", "phase": "commentary"},
            {"role": "assistant", "content": "Done.", "phase": "final_answer"},
            {"type": "function_call", "call_id": "c1", "name": "Bash", "arguments": "{}"},
        ])
    );
}

/// A text with no stored phase (an answer from another provider, or saved
/// before haest kept phases) gets one from its place: before the answer's
/// first call it is commentary, in an answer that calls nothing it is the
/// final answer. After a call it gets none.
#[test]
fn an_unlabelled_text_gets_its_phase_from_its_place() {
    let text = AssistantPart::text;
    let history = [
        answer(vec![text("note"), call("c1"), text("after")]),
        answer(vec![text("answer")]),
    ];
    let want = vec![said("commentary"), None, said("final_answer")];
    assert_eq!(sent_phases(&history, "go", "gpt-5.5"), want);
    assert_eq!(sent_phases(&history, "go", "muse-ember-1.1-free"), want);
}

/// Muse models refuse a commentary item replayed while a call of the same
/// answer waits for its output (OpenCode's `rejectsPendingCommentary`): a
/// commentary text after a call goes without its phase there. Text before
/// the call, a final answer after it, and every other model keep theirs.
#[test]
fn a_muse_model_gets_no_commentary_phase_after_a_call_of_the_same_answer() {
    let note = |t: &str| AssistantPart::text_with_phase(t, NOTE);
    let history = [
        answer(vec![
            note("before"),
            call("c1"),
            note("after"),
            AssistantPart::text_with_phase("end", FINAL),
        ]),
        answer(vec![note("next answer")]),
    ];
    let (c, f) = (said("commentary"), said("final_answer"));
    let all = vec![c.clone(), c.clone(), f.clone(), c.clone()];
    let muse = vec![c.clone(), None, f, c];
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
        AssistantPart::text_with_phase("after", NOTE),
    ])];
    let body = |model: &str| {
        let req = ProviderRequest::new(model, history.clone());
        build_responses_body(&ResponsesOptions::new("go", "k"), &req)
    };
    let text_item = |body: Value| body["input"][1].clone();
    assert_eq!(text_item(body("muse-ember-1.1-free")).get("phase"), None);
    assert_eq!(text_item(body("gpt-5.5"))["phase"], "commentary");
}
