//! One model call's stream, told the host as it comes.

use super::Turn;
use crate::{
    agent::call_ids::CallIds,
    deps::AgentHooks,
    events::LoopEvent,
    messages::{AssistantMessage, AssistantPart, StopReason},
    provider::{ProviderEvent, ProviderRequest, ResolvedModel, clamped_warning},
};

impl Turn<'_> {
    /// `resolved`'s answer to `req`, each piece of its stream an event as it
    /// arrives. Each call gets its id from `ids` as its start streams, so the
    /// host hears of a call under the id its answer and its result carry. A
    /// call the provider sent again at a lower output cap is a warning to
    /// the human, through `hooks`.
    pub(in crate::agent) async fn stream(
        &mut self,
        resolved: &ResolvedModel,
        req: ProviderRequest,
        ids: &mut CallIds,
        hooks: &dyn AgentHooks,
    ) -> AssistantMessage {
        let mut ids = ids.answer();
        let mut msg = resolved
            .complete_streaming(req, |ev| match ev {
                ProviderEvent::TextDelta(text) => self.sink.emit(LoopEvent::TextDelta { text }),
                ProviderEvent::ThinkingDelta(text) => {
                    self.sink.emit(LoopEvent::ThinkingDelta { text });
                }
                ProviderEvent::ToolCallStart { id, name } => {
                    let id = ids.start(id, &name);
                    self.sink.emit(LoopEvent::ToolCallStart { id, name });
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
        msg
    }
}
