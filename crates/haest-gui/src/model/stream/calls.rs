//! A model call's output landing in the stream: its deltas, its whole
//! answer, which replaces them, and its tool calls' results.

use haest::core::messages::{AssistantMessage, AssistantPart, StopReason, ToolCall};
use haest::mods::__private::text::inert;
use haest::mods::approval_preview;

use super::{ItemKind, NoticeLevel, Stream, ToolCard, ToolStatus, input_preview};

impl Stream {
    pub(super) fn delta(&mut self, text: &str, thinking: bool) {
        self.call_start.get_or_insert(self.items.len());
        let last = self.items.len().checked_sub(1);
        if let Some(ix) = last {
            let grew = match &mut self.items[ix].kind {
                // Added to a row that is already made inert.
                ItemKind::Answer {
                    text: t,
                    live: true,
                } if !thinking => {
                    t.push_str(&inert(text));
                    true
                }
                ItemKind::Thinking {
                    text: t,
                    live: true,
                } if thinking => {
                    t.push_str(&inert(text));
                    true
                }
                _ => false,
            };
            if grew {
                self.touch(ix);
                return;
            }
        }
        self.close_live();
        let text = text.to_string();
        self.push(if thinking {
            ItemKind::Thinking { text, live: true }
        } else {
            ItemKind::Answer { text, live: true }
        });
    }

    /// The model call's whole answer: it replaces what its deltas built. A
    /// failed call says why in a notice, there, which the turn end it
    /// causes does not repeat.
    pub(super) fn answer(&mut self, message: &AssistantMessage) {
        if let Some(start) = self.call_start.take() {
            self.items.truncate(start);
        }
        self.streaming = false;
        self.parts(message);
        if message.stop_reason == StopReason::Error {
            let why = message
                .error_message
                .clone()
                .unwrap_or_else(|| "the model call failed".into());
            self.notice(NoticeLevel::Error, &why);
            self.failed = Some(why);
        }
    }

    /// An answer's parts as items; its tool calls are one batch.
    pub(super) fn parts(&mut self, message: &AssistantMessage) {
        let calls = message.tool_calls().count();
        let batch = self.batches;
        if calls > 0 {
            self.batches += 1;
        }
        for part in &message.content {
            match part {
                AssistantPart::Thinking { thinking, .. } if !thinking.trim().is_empty() => {
                    self.push(ItemKind::Thinking {
                        text: thinking.clone(),
                        live: false,
                    });
                }
                AssistantPart::Text { text, .. } if !text.trim().is_empty() => {
                    self.push(ItemKind::Answer {
                        text: text.clone(),
                        live: false,
                    });
                }
                AssistantPart::ToolCall(call) => {
                    self.push(ItemKind::Tool(ToolCard {
                        call_id: call.id.clone(),
                        name: approval_preview(&call.name),
                        preview: input_preview(&call.name, &call.input),
                        input: Some(call.input.clone()),
                        status: ToolStatus::Running,
                        result: None,
                        title: None,
                        batch,
                        batch_size: calls,
                    }));
                }
                _ => {}
            }
        }
    }

    /// A tool call's answer lands on its card (a card is made when the call
    /// was never seen: it came before this peer joined).
    pub(super) fn result(
        &mut self,
        call: &ToolCall,
        content: &str,
        title: Option<String>,
        status: ToolStatus,
    ) {
        let found = self
            .items
            .iter()
            .rposition(|it| matches!(&it.kind, ItemKind::Tool(c) if c.call_id == call.id));
        let ix = match found {
            Some(ix) => ix,
            None => {
                self.push(ItemKind::Tool(ToolCard {
                    call_id: call.id.clone(),
                    name: approval_preview(&call.name),
                    preview: input_preview(&call.name, &call.input),
                    input: Some(call.input.clone()),
                    status: ToolStatus::Running,
                    result: None,
                    title: None,
                    batch: self.batches,
                    batch_size: 1,
                }));
                self.batches += 1;
                self.items.len() - 1
            }
        };
        if let ItemKind::Tool(card) = &mut self.items[ix].kind {
            card.status = status;
            card.result = Some(inert(content).into_owned());
            // The tool's own words, from a mod's tool too.
            card.title = title.as_deref().map(approval_preview);
            if card.input.is_none() {
                card.preview = input_preview(&call.name, &call.input);
                card.input = Some(call.input.clone());
            }
        }
        self.touch(ix);
    }
}
