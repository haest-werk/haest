//! One model call's stream, told the host as it comes.

use super::Turn;
use crate::{
    events::LoopEvent,
    messages::{AssistantMessage, AssistantPart, Message, StopReason},
    provider::{ProviderEvent, ProviderRequest, ResolvedModel},
};

impl Turn<'_> {
    /// `resolved`'s answer to `req`, a model call after `history`, each
    /// piece of its stream an event as it arrives. A durable run gives each
    /// call its id as its start streams
    /// ([`CallIds`](crate::agent::call_ids::CallIds)), so the host hears of
    /// a call under the id its answer and its result carry.
    pub(in crate::agent) async fn stream(
        &mut self,
        resolved: &ResolvedModel,
        req: ProviderRequest,
        history: &[Message],
    ) -> AssistantMessage {
        let durable = self.journal.is_some();
        if durable {
            self.call_ids.answering(history);
        }
        let mut msg = resolved
            .complete_streaming(req, |ev| match ev {
                ProviderEvent::TextDelta(text) => self.sink.emit(LoopEvent::TextDelta { text }),
                ProviderEvent::ThinkingDelta(text) => {
                    self.sink.emit(LoopEvent::ThinkingDelta { text });
                }
                ProviderEvent::ToolCallStart { id, name } => {
                    let id = if durable { self.call_ids.start(id) } else { id };
                    self.sink.emit(LoopEvent::ToolCallStart { id, name });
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
        } else if durable {
            self.call_ids.unique(&mut msg);
        }
        msg
    }
}
