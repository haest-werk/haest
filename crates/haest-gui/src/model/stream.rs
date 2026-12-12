//! One agent's conversation as the stream view shows it: a list of items,
//! built from the frames as they arrive.
//!
//! A model call's text streams in as deltas, but the ring drops those once
//! the call's `assistant` frame is in (a late peer gets the `assistant`
//! alone), so the `assistant` frame is the truth: it replaces whatever the
//! deltas built for that call.

mod calls;
mod item;
mod preview;
mod turn_end;

use haest::core::{
    LoopEvent,
    messages::{Message, ToolCall, went_by},
};
use haest::mods::approval_preview;
use serde_json::Map;

pub use item::{AgentPhase, Item, ItemKind, NoticeLevel, ToolCard, ToolStatus};
pub use preview::{input_preview, one_line};
pub use turn_end::TurnSummary;
pub(crate) use turn_end::stop_words;

/// One agent's stream.
#[derive(Debug, Default, Clone)]
pub struct Stream {
    /// Its rows, oldest first.
    pub items: Vec<Item>,
    /// Where the running model call's items begin.
    call_start: Option<usize>,
    /// What this turn's failed model call said in its notice: the turn end
    /// it causes says it again, and shows no copy.
    failed: Option<String>,
    /// Batches so far in this stream (a batch = the tool calls of one answer).
    batches: usize,
    next_uid: u64,
    next_rev: u64,
    /// A model call is streaming now.
    pub streaming: bool,
}

impl Stream {
    /// An empty stream.
    pub fn new() -> Self {
        Self::default()
    }

    /// A row at the end. Every row comes through here, where its text is
    /// made safe to draw ([`ItemKind::made_inert`]).
    fn push(&mut self, kind: ItemKind) {
        self.next_uid += 1;
        self.next_rev += 1;
        self.items.push(Item {
            uid: self.next_uid,
            rev: self.next_rev,
            kind: kind.made_inert(),
        });
    }

    /// `hint` under the turn end just pushed: how the person goes on, for
    /// main's turn only, which the session knows.
    pub(super) fn hint(&mut self, hint: &'static str) {
        let Some(ix) = self.items.len().checked_sub(1) else {
            return;
        };
        if let ItemKind::TurnEnd(end) = &mut self.items[ix].kind {
            end.hint = Some(hint);
            self.touch(ix);
        }
    }

    fn touch(&mut self, ix: usize) {
        self.next_rev += 1;
        self.items[ix].rev = self.next_rev;
    }

    /// Every live text block is done.
    fn close_live(&mut self) {
        for ix in 0..self.items.len() {
            let changed = match &mut self.items[ix].kind {
                ItemKind::Answer { live, .. } | ItemKind::Thinking { live, .. } if *live => {
                    *live = false;
                    true
                }
                _ => false,
            };
            if changed {
                self.touch(ix);
            }
        }
    }

    /// A line for the human, as the views draw it: through
    /// [`approval_preview`], so a provider's error body, a mod's words or a
    /// peer's reason cannot hide part of it.
    pub fn notice(&mut self, level: NoticeLevel, text: impl Into<String>) {
        self.push(ItemKind::Notice {
            level,
            text: text.into(),
        });
    }

    /// A subagent of this agent started or stopped: one row per subagent,
    /// its phase moved on in place.
    pub fn agent(&mut self, id: &str, name: &str, description: &str, phase: AgentPhase) {
        let row = self
            .items
            .iter()
            .rposition(|i| matches!(&i.kind, ItemKind::Agent { id: x, .. } if x == id));
        if let Some(ix) = row {
            if let ItemKind::Agent { phase: p, .. } = &mut self.items[ix].kind {
                *p = phase;
            }
            self.touch(ix);
            return;
        }
        // The model's words, drawn as an ask's are.
        self.push(ItemKind::Agent {
            id: id.into(),
            name: approval_preview(name),
            description: approval_preview(description),
            phase,
        });
    }

    /// Frames were lost here.
    pub fn lost(&mut self, missed: Option<u64>) {
        self.close_live();
        self.call_start = None;
        self.failed = None;
        self.streaming = false;
        self.push(ItemKind::Lost {
            missed,
            caught_up: false,
        });
    }

    /// One of the conversation's events.
    pub fn event(&mut self, ev: &LoopEvent) {
        match ev {
            LoopEvent::User { message } => {
                self.close_live();
                self.push(ItemKind::User {
                    text: message.content.clone(),
                });
            }
            LoopEvent::ModelStart { .. } => {
                self.close_live();
                self.call_start = Some(self.items.len());
                self.streaming = true;
            }
            LoopEvent::TextDelta { text } => self.delta(text, false),
            LoopEvent::ThinkingDelta { text } => self.delta(text, true),
            LoopEvent::ToolCallStart { id, name } => {
                self.close_live();
                self.call_start.get_or_insert(self.items.len());
                self.push(ItemKind::Tool(ToolCard {
                    call_id: id.clone(),
                    name: approval_preview(name),
                    input: None,
                    preview: String::new(),
                    status: ToolStatus::Running,
                    result: None,
                    title: None,
                    batch: self.batches,
                    batch_size: 0,
                }));
            }
            LoopEvent::Assistant { message } => self.answer(message),
            LoopEvent::ToolResult {
                call,
                message,
                output,
                duration_ms,
            } => {
                let error = output.is_error || message.is_error;
                let status = ToolStatus::Done {
                    ms: Some(*duration_ms),
                    error,
                };
                self.result(call, &message.content, output.title.clone(), status);
            }
            LoopEvent::Guard { text } => self.push(ItemKind::Guard { text: text.clone() }),
            LoopEvent::TurnEnd {
                stop_reason,
                usage,
                duration_ms,
                error,
                limit,
                error_kind,
                wound_down,
                ..
            } => {
                self.close_live();
                self.call_start = None;
                self.streaming = false;
                // A failed call's notice said it where the call failed.
                let said = self.failed.take();
                let error = error.as_deref().filter(|e| said.as_deref() != Some(*e));
                let error = error.map(approval_preview);
                self.push(ItemKind::TurnEnd(TurnSummary {
                    stop_reason: stop_reason.as_str().to_string(),
                    limit: *limit,
                    duration_ms: *duration_ms,
                    usage: usage.clone(),
                    error,
                    error_kind: error_kind.map(|k| k.as_str().to_string()),
                    wound_down: wound_down.map(|m| m.to_string()),
                    hint: None,
                }));
            }
            // A newer event this build does not know: nothing to show.
            _ => {}
        }
    }

    /// The conversation as `history` has it, as it went by
    /// ([`went_by`]): the stream starts over from its messages (the loop's
    /// own nudge as its notice, a quiet nudge only before a reply that
    /// showed, no answer the loop kept from the human), and says that
    /// frames were lost.
    pub fn from_history(messages: &[Message], missed: Option<u64>) -> Self {
        let mut s = Self::new();
        let shown = (messages.iter().enumerate()).filter(|&(at, _)| went_by(messages, at));
        for (_, message) in shown {
            match message {
                Message::User(u) if u.nudge.is_some() => s.push(ItemKind::Guard {
                    text: u.content.clone(),
                }),
                Message::User(u) => s.push(ItemKind::User {
                    text: u.content.clone(),
                }),
                Message::Assistant(a) => s.parts(a),
                Message::Tool(t) => {
                    let call = ToolCall {
                        id: t.tool_call_id.clone(),
                        name: t.tool_name.clone(),
                        input: Map::new(),
                    };
                    let status = ToolStatus::Done {
                        ms: None,
                        error: t.is_error,
                    };
                    s.result(&call, &t.content, None, status);
                }
                _ => {}
            }
        }
        s.push(ItemKind::Lost {
            missed,
            caught_up: true,
        });
        s
    }
}
