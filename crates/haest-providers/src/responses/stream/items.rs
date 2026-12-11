//! The output items a Responses stream folds: each one's start, its
//! deltas and its final form.

use haest_core::{
    messages::{AssistantPart, TextPhase, ToolCall},
    provider::ProviderEvent,
};
use serde_json::Value;

use super::ResponsesFold;
use crate::{
    driver::{PartAcc, str_field, text_of},
    send::random_hex,
};

impl ResponsesFold {
    pub(super) fn append_to(
        &mut self,
        index: u64,
        thinking: bool,
        delta: &str,
    ) -> Option<ProviderEvent> {
        match (&mut self.items.get_mut(&index)?.part, thinking) {
            (AssistantPart::Text { text, .. }, false) => {
                text.push_str(delta);
                Some(ProviderEvent::TextDelta(delta.to_string()))
            }
            (AssistantPart::Thinking { thinking, .. }, true) => {
                thinking.push_str(delta);
                Some(ProviderEvent::ThinkingDelta(delta.to_string()))
            }
            _ => None,
        }
    }

    pub(super) fn item_added(&mut self, index: u64, item: &Value) -> Option<ProviderEvent> {
        let part = match item.get("type").and_then(Value::as_str)? {
            "reasoning" => AssistantPart::Thinking {
                thinking: String::new(),
                signature: None,
                redacted: None,
            },
            "message" => {
                let mut phase = None;
                take_phase(&mut phase, item);
                AssistantPart::text_with_phase("", phase)
            }
            // The id the start streams under is the call's for good: one
            // the item does not name is given here.
            "function_call" => AssistantPart::ToolCall(ToolCall {
                id: (text_of(item.get("call_id")).map(str::to_string))
                    .unwrap_or_else(|| format!("call_{}", random_hex(8))),
                name: str_field(item, "name"),
                input: Default::default(),
            }),
            _ => return None,
        };
        let start = match &part {
            AssistantPart::ToolCall(c) => Some(ProviderEvent::ToolCallStart {
                id: c.id.clone(),
                name: c.name.clone(),
            }),
            _ => None,
        };
        self.items.insert(index, PartAcc::new(part));
        start
    }

    /// The final item replaces what the deltas built: it is the replayable form.
    pub(super) fn item_done(&mut self, index: u64, item: &Value) {
        let Some(acc) = self.items.get_mut(&index) else {
            return;
        };
        match (item.get("type").and_then(Value::as_str), &mut acc.part) {
            (
                Some("reasoning"),
                AssistantPart::Thinking {
                    thinking,
                    signature,
                    ..
                },
            ) => {
                let summary: Vec<&str> = item
                    .get("summary")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.get("text").and_then(Value::as_str))
                    .collect();
                let summary = summary.join("\n\n");
                if !summary.is_empty() {
                    *thinking = summary;
                }
                if let Some(enc) = text_of(item.get("encrypted_content")) {
                    *signature = Some(enc.to_string());
                }
            }
            (Some("message"), AssistantPart::Text { text, phase, .. }) => {
                take_phase(phase, item);
                let content = item.get("content").and_then(Value::as_array);
                let Some(content) = content.filter(|c| !c.is_empty()) else {
                    return;
                };
                let piece = |c: &Value| {
                    let key = if c.get("type").and_then(Value::as_str) == Some("output_text") {
                        "text"
                    } else {
                        "refusal"
                    };
                    c.get(key).and_then(Value::as_str).unwrap_or("").to_string()
                };
                *text = content.iter().map(piece).collect();
                self.refused |= content
                    .iter()
                    .any(|c| c.get("type").and_then(Value::as_str) == Some("refusal"));
            }
            // The call keeps the id its start streamed under.
            (Some("function_call"), AssistantPart::ToolCall(_)) => {
                if let Some(args) = item.get("arguments").and_then(Value::as_str) {
                    acc.json = args.to_string();
                }
            }
            _ => {}
        }
    }
}

/// The `phase` a message `item` says, onto `phase`, as OpenCode's
/// `messagePhase` reads it: a word haest knows sets it, an explicit `null`
/// clears it, and a word haest does not know, or no `phase` key, says
/// nothing, so the phase the item started with stands.
fn take_phase(phase: &mut Option<TextPhase>, item: &Value) {
    match item.get("phase") {
        Some(Value::Null) => *phase = None,
        Some(Value::String(word)) => {
            if let Ok(said) = word.parse() {
                *phase = Some(said);
            }
        }
        _ => {}
    }
}
