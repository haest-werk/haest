//! A loaded session's history told the client again, as `session/load`
//! asks: the user's messages, the agent's, every tool call and its result,
//! then the task list. What the loop put in itself is told as it went by
//! ([`went_by`]): its nudges as notices (a quiet nudge only before a reply
//! that showed), a reply it kept from the human not at all.

use std::path::Path;

use agent_client_protocol::v1::schema::{SessionUpdate, ToolCallStatus, ToolCallUpdate};
use haest_core::{AssistantPart, Message, ToolSourceRef, messages::went_by, task_board::Task};
use haest_wire::Level;

use crate::{
    tell::{Teller, agent_text, agent_thought, user_text},
    translate::{new_call, plan, result_fields},
};

/// Tell `history` (and the task list, `tasks`) to the client as updates of
/// the session `tell` speaks for; `tools` say each call's kind.
pub(crate) fn replay(
    tell: &Teller,
    history: &[Message],
    tasks: &[Task],
    tools: &ToolSourceRef,
    cwd: &Path,
) {
    let callable = tools.callable();
    let kind = |name: &str| {
        callable
            .get(name)
            .map(|t| t.kind().to_string())
            .unwrap_or_default()
    };
    let shown = (history.iter().enumerate()).filter(|&(at, _)| went_by(history, at));
    for (_, message) in shown {
        match message {
            // The loop's own nudge, as the live turn told it.
            Message::User(m) if m.nudge.is_some() => tell.notice(Level::Warning, &m.content),
            Message::User(m) => tell.tell(user_text(m.content.clone())),
            Message::Assistant(m) => {
                for part in &m.content {
                    match part {
                        AssistantPart::Text { text, .. } if !text.is_empty() => {
                            tell.tell(agent_text(text.clone()));
                        }
                        AssistantPart::Thinking { thinking, .. } if !thinking.is_empty() => {
                            tell.tell(agent_thought(thinking.clone()));
                        }
                        AssistantPart::ToolCall(call) => {
                            let entry =
                                new_call(call, &kind(&call.name), cwd, ToolCallStatus::InProgress);
                            tell.tell(SessionUpdate::ToolCall(entry));
                        }
                        _ => {}
                    }
                }
            }
            Message::Tool(m) => {
                let fields = result_fields(&kind(&m.tool_name), m.is_error, &m.content, None, None);
                let update = ToolCallUpdate::new(m.tool_call_id.clone(), fields);
                tell.tell(SessionUpdate::ToolCallUpdate(update));
            }
            // A change to the tool list, and a message newer than this crate.
            _ => {}
        }
    }
    if !tasks.is_empty() {
        tell.tell(SessionUpdate::Plan(plan(tasks)));
    }
}

#[cfg(test)]
mod tests;
