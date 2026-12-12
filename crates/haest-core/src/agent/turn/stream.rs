//! One model call's stream, told the host as it comes.

use super::{Turn, ending::stays_quiet};
use crate::{
    agent::call_ids::CallIds,
    deps::AgentHooks,
    events::{EventSink, LoopEvent},
    messages::{AssistantMessage, AssistantPart, StopReason},
    provider::{ProviderEvent, ProviderRequest, ResolvedModel, clamped_warning},
};

impl Turn<'_> {
    /// `resolved`'s answer to `req`, each piece of its stream an event as it
    /// arrives. Each call gets its id from `ids` as its start streams, so the
    /// host hears of a call under the id its answer and its result carry. A
    /// call the provider sent again at a lower output cap is a warning to
    /// the human, through `hooks`.
    ///
    /// A quiet call (the reply to the quiet nudge, ending.rs) is given
    /// `held`, the events already waiting on it (the nudge's notice), and
    /// holds its text and thinking after them until its first tool call
    /// streams, then tells them all and goes on as any other; an answer
    /// that ends with no call and did not fail never tells them, and is
    /// marked [`hidden`](AssistantMessage::hidden) when it still held them
    /// (one stopped after its call started streaming was shown).
    pub(in crate::agent) async fn stream(
        &mut self,
        resolved: &ResolvedModel,
        req: ProviderRequest,
        ids: &mut CallIds,
        hooks: &dyn AgentHooks,
        mut held: Option<Vec<LoopEvent>>,
    ) -> AssistantMessage {
        let mut ids = ids.answer();
        let sink = &mut *self.sink;
        let mut msg = resolved
            .complete_streaming(req, |ev| match ev {
                ProviderEvent::TextDelta(text) => {
                    tell(sink, &mut held, LoopEvent::TextDelta { text })
                }
                ProviderEvent::ThinkingDelta(text) => {
                    tell(sink, &mut held, LoopEvent::ThinkingDelta { text });
                }
                ProviderEvent::ToolCallStart { id, name } => {
                    release(sink, held.take());
                    let id = ids.start(id, &name);
                    sink.emit(LoopEvent::ToolCallStart { id, name });
                }
                ProviderEvent::MaxTokensClamped { from, to } => {
                    hooks.on_warning(&clamped_warning(from, to));
                }
                // The answer itself; complete_streaming keeps it.
                ProviderEvent::Done(_) => {}
            })
            .await;
        if matches!(msg.stop_reason, StopReason::Error | StopReason::Aborted) {
            // A failed answer runs no tool, so a call in it would stay in
            // history with no result, and the next request would be refused.
            msg.content
                .retain(|part| !matches!(part, AssistantPart::ToolCall(_)));
        } else {
            ids.finish(&mut msg);
        }
        if stays_quiet(&msg) {
            // Marked in history (and the session file) as kept from the
            // human, so a reader of the turn's answer goes past it.
            msg.hidden = held.is_some();
        } else {
            release(&mut *self.sink, held);
        }
        msg
    }
}

/// `ev` told now, or held while the call is quiet.
fn tell(sink: &mut dyn EventSink, held: &mut Option<Vec<LoopEvent>>, ev: LoopEvent) {
    match held {
        Some(held) => held.push(ev),
        None => sink.emit(ev),
    }
}

/// What a quiet call held, told in order.
fn release(sink: &mut dyn EventSink, held: Option<Vec<LoopEvent>>) {
    for ev in held.into_iter().flatten() {
        sink.emit(ev);
    }
}
