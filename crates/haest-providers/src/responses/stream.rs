//! Folding the Responses API's SSE events into one assistant message.
//!
//! Output items arrive keyed by `output_index` and are folded into parts in
//! that order, because a replayed reasoning item must sit right before the
//! item it produced. `output_item.done` carries each item's final form
//! (encrypted reasoning, complete arguments) and wins over the deltas, but
//! not over a call's id: that is the one its start streamed under.

mod items;

use std::collections::BTreeMap;

use haest_core::{
    catalog::ModelPricing,
    messages::{AssistantMessage, AssistantPart, StopReason},
    provider::{ProviderEvent, ProviderRequest, book_priced_cost, mark_stream_failed},
    remedy::{Limit, Remedies},
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::{
    driver::{PartAcc, Step, StreamFold, count, openai_json, parse_args, text_of},
    estimate::UsageEstimate,
    send::Refusal,
    sse::SseEvent,
};

pub(crate) struct ResponsesFold {
    msg: AssistantMessage,
    items: BTreeMap<u64, PartAcc>,
    /// Set once a message item carried a refusal instead of text.
    refused: bool,
    incomplete: Option<String>,
    /// The configured price of the model asked for: the API reports no cost.
    price: Option<ModelPricing>,
    /// The host's remedies when the request asked for a reasoning summary:
    /// what follows OpenAI's refusal of that summary. None for a request
    /// that asked for none, which a remedy to stop asking would only mislead.
    summary_remedies: Option<Remedies>,
    /// Every count comes with the response's end (`response.completed`,
    /// `.incomplete` or `.failed`).
    estimate: UsageEstimate,
}

impl ResponsesFold {
    pub(super) fn new(
        provider_id: &str,
        req: &ProviderRequest,
        price: Option<ModelPricing>,
    ) -> Self {
        Self {
            msg: AssistantMessage::start(provider_id, &req.model),
            items: BTreeMap::new(),
            refused: false,
            incomplete: None,
            price,
            summary_remedies: None,
            estimate: UsageEstimate::of_request(req),
        }
    }

    /// The same fold for a request that asked for a reasoning summary, the
    /// host's `remedies` added after OpenAI's refusal of it.
    pub(super) fn asking_for_summary(mut self, remedies: Remedies) -> Self {
        self.summary_remedies = Some(remedies);
        self
    }

    fn apply_response(&mut self, r: &Value) {
        if let Some(model) = text_of(r.get("model")) {
            self.msg.model = model.to_string();
        }
        let Some(u) = r.get("usage").filter(|u| u.is_object()) else {
            return;
        };
        self.estimate.counted();
        let cached = count(u.pointer("/input_tokens_details/cached_tokens"));
        let written = count(u.pointer("/input_tokens_details/cache_write_tokens"));
        let usage = &mut self.msg.usage;
        usage.input = count(u.get("input_tokens")).saturating_sub(cached.saturating_add(written));
        usage.cache_read = cached;
        usage.cache_write = written;
        usage.output = count(u.get("output_tokens"));
        usage.reasoning = count(u.pointer("/output_tokens_details/reasoning_tokens"));
    }
}

fn keep(p: &AssistantPart) -> bool {
    match p {
        AssistantPart::Text { text, .. } => !text.is_empty(),
        AssistantPart::Thinking {
            thinking,
            signature,
            ..
        } => !thinking.is_empty() || signature.as_deref().is_some_and(|s| !s.is_empty()),
        _ => true,
    }
}

impl StreamFold for ResponsesFold {
    fn on_event(&mut self, sse: &SseEvent, out: &mut Vec<ProviderEvent>) -> Result<Step, String> {
        let ev = openai_json(sse)?;
        let kind = ev
            .get("type")
            .and_then(Value::as_str)
            .or(sse.event.as_deref())
            .unwrap_or("");
        let index = count(ev.get("output_index"));
        let delta = ev.get("delta").and_then(Value::as_str).unwrap_or("");
        let event = match kind {
            "response.output_item.added" => ev.get("item").and_then(|i| self.item_added(index, i)),
            "response.output_text.delta" => self.append_to(index, false, delta),
            "response.reasoning_summary_text.delta" => self.append_to(index, true, delta),
            "response.reasoning_summary_part.added" if count(ev.get("summary_index")) > 0 => {
                self.append_to(index, true, "\n\n")
            }
            "response.function_call_arguments.delta" => {
                if let Some(acc) = self.items.get_mut(&index) {
                    acc.json.push_str(delta);
                }
                None
            }
            "response.output_item.done" => {
                if let Some(item) = ev.get("item") {
                    self.item_done(index, item);
                }
                None
            }
            "response.completed" => {
                self.apply_response(ev.get("response").unwrap_or(&Value::Null));
                None
            }
            "response.incomplete" => {
                let r = ev.get("response").unwrap_or(&Value::Null);
                self.apply_response(r);
                let reason = r
                    .pointer("/incomplete_details/reason")
                    .and_then(Value::as_str);
                self.incomplete = Some(reason.unwrap_or("unknown").to_string());
                None
            }
            "response.failed" => {
                // The failed response says what it used, when it does.
                let r = ev.get("response").unwrap_or(&Value::Null);
                self.apply_response(r);
                let message = r.pointer("/error/message").and_then(Value::as_str);
                return Err(message.unwrap_or("response failed").to_string());
            }
            "error" => {
                let message = ev.get("message").and_then(Value::as_str);
                return Err(message.unwrap_or("stream error").to_string());
            }
            _ => None,
        };
        self.estimate.answered();
        out.extend(event);
        Ok(Step::Continue)
    }

    /// Parts in output order. A failed stream never keeps a half-built tool
    /// call, but its output counts toward the estimate of a stream cut
    /// before the response's end said what it used.
    fn finish(mut self, failure: Option<&str>, cancel: &CancellationToken) -> AssistantMessage {
        let complete = failure.is_none();
        if !complete {
            let streamed = self.items.values().map(PartAcc::written).sum();
            self.estimate.book(&mut self.msg.usage, streamed);
        }
        let parts: Vec<AssistantPart> = std::mem::take(&mut self.items)
            .into_values()
            .map(|acc| match acc.part {
                AssistantPart::ToolCall(mut c) => {
                    c.input = parse_args(&acc.json);
                    AssistantPart::ToolCall(c)
                }
                part => part,
            })
            .collect();
        let has_tool_call = parts
            .iter()
            .any(|p| matches!(p, AssistantPart::ToolCall(_)));
        self.msg.content = parts
            .into_iter()
            .filter(|p| keep(p) && (complete || !matches!(p, AssistantPart::ToolCall(_))))
            .collect();
        book_priced_cost(&mut self.msg.usage, self.price.as_ref());
        if let Some(err) = failure {
            mark_stream_failed(&mut self.msg, cancel, err);
            return self.msg;
        }
        let incomplete = match self.incomplete.as_deref() {
            Some("max_output_tokens") => Some(StopReason::MaxTokens),
            Some("content_filter") => Some(StopReason::Refusal),
            _ => None,
        };
        if let Some(reason) = incomplete {
            self.msg.stop_reason = reason;
        } else if has_tool_call {
            self.msg.stop_reason = StopReason::ToolUse;
        } else if self.refused {
            self.msg.stop_reason = StopReason::Refusal;
        }
        self.msg
    }

    /// OpenAI's message, and after its refusal of the summary this request
    /// asked for (400, `unsupported_value` on `reasoning.summary`: an
    /// organization it has not verified) the host's remedy for
    /// [`Limit::ThinkingSummary`], its way to stop asking.
    fn refused(&self, refusal: &Refusal) -> String {
        let text = refusal.to_string();
        match &self.summary_remedies {
            Some(remedies) if refusal.is(400, "reasoning.summary", "unsupported_value") => {
                remedies.add_to(text, Limit::ThinkingSummary)
            }
            _ => text,
        }
    }
}
