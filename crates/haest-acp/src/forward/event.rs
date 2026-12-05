//! One agent's loop events told the client: its text and reasoning, its
//! tool calls as they start, run and end, and a cap's word at its turn's
//! end.

use agent_client_protocol::v1::schema::{
    SessionId, SessionUpdate, ToolCall as AcpCall, ToolCallContent, ToolCallStatus, ToolCallUpdate,
    ToolCallUpdateFields,
};
use haest_core::{
    AssistantMessage, AssistantPart, LoopEvent, StopReason, ToolCall, ToolOutput, ToolResultMessage,
};
use haest_mods::approval_preview;
use haest_wire::Level;

use super::{Forwarder, Said};
use crate::{
    state::Held,
    tell::{agent_text, agent_thought},
    translate::{call_fields, new_call, result_fields, tool_kind},
};

impl Forwarder {
    /// One loop event of an agent whose updates go to `session`; `main`
    /// for the conversation's own (the task list and a turn's end are its).
    pub(super) fn event(
        &mut self,
        session: &SessionId,
        said: &mut Said,
        ev: &LoopEvent,
        main: bool,
    ) {
        // A turn that waits goes on in this process (its alarm, its event),
        // and the call it waits on gets its result then. One that ended
        // leaves a call the client holds with no result for good: it ends
        // failed, and its card says why.
        if let LoopEvent::TurnEnd { stop_reason, .. } = ev
            && *stop_reason != StopReason::Waiting
        {
            for id in self.announced.ended(session) {
                let why = ToolCallContent::from("The turn ended before this call had a result.");
                let failed = (ToolCallUpdateFields::new())
                    .status(ToolCallStatus::Failed)
                    .content(vec![why]);
                let update = ToolCallUpdate::new(id, failed);
                self.tell
                    .send(session, SessionUpdate::ToolCallUpdate(update));
            }
        }
        match ev {
            LoopEvent::ModelStart { .. } => *said = Said::default(),
            LoopEvent::TextDelta { text } => {
                said.text = true;
                self.tell.send(session, agent_text(text.clone()));
            }
            LoopEvent::ThinkingDelta { text } => {
                said.thinking = true;
                self.tell.send(session, agent_thought(text.clone()));
            }
            // Titled with the tool's name until its input is known: the
            // model's, so shown as every title is.
            LoopEvent::ToolCallStart { id, name } => {
                let kind = tool_kind(&self.kind(name));
                let title = approval_preview(name);
                let call = AcpCall::new(id.clone(), title.clone())
                    .kind(kind)
                    .status(ToolCallStatus::Pending);
                said.started.insert(id.clone());
                self.announced
                    .told(session, id, name, Some(&title), Some(&[]));
                self.tell.send(session, SessionUpdate::ToolCall(call));
            }
            LoopEvent::Assistant { message } => self.answer(session, said, message),
            LoopEvent::ToolResult {
                call,
                message,
                output,
                ..
            } => self.result(session, call, message, output),
            LoopEvent::Guard { text } if main => self.tell.notice(Level::Warning, text),
            // A cap or the budget stopped the turn: the human hears why, and
            // for a turn cap that a message goes on. A turn that failed says
            // so in the prompt's answer instead.
            LoopEvent::TurnEnd {
                stop_reason,
                error: Some(error),
                limit,
                ..
            } if main && !matches!(stop_reason, StopReason::Error | StopReason::Aborted) => {
                match limit.and_then(|l| l.next_turn_hint()) {
                    Some(hint) => self.tell.notice(Level::Warning, &format!("{error} {hint}")),
                    None => self.tell.notice(Level::Warning, error),
                }
            }
            // The user's own message (the client shows what it sent), a
            // subagent's guard and turn end, an event newer than this crate.
            _ => {}
        }
    }

    /// A complete answer: what its stream did not say (its reasoning and
    /// text), then each of its calls running, the client told its input.
    fn answer(&mut self, session: &SessionId, said: &Said, message: &AssistantMessage) {
        if !said.thinking {
            let thought: String = message
                .content
                .iter()
                .filter_map(|p| match p {
                    AssistantPart::Thinking { thinking, .. } => Some(thinking.as_str()),
                    _ => None,
                })
                .collect();
            if !thought.is_empty() {
                self.tell.send(session, agent_thought(thought));
            }
        }
        let text = message.text();
        if !said.text && !text.is_empty() {
            self.tell.send(session, agent_text(text));
        }
        for call in message.tool_calls() {
            let kind = self.kind(&call.name);
            let running = ToolCallStatus::InProgress;
            let (id, tool) = (&call.id, &call.name);
            let update = if said.started.contains(id) {
                let fields = call_fields(call, &kind, &self.cwd).status(running);
                let (title, content) = (fields.title.as_deref(), fields.content.as_deref());
                self.announced.told(session, id, tool, title, content);
                SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(id.clone(), fields))
            } else {
                let entry = new_call(call, &kind, &self.cwd, running);
                let (title, content) = (Some(&entry.title[..]), Some(&entry.content[..]));
                self.announced.told(session, id, tool, title, content);
                SessionUpdate::ToolCall(entry)
            };
            self.tell.send(session, update);
        }
    }

    /// A call's result: the call told first when the client was not told
    /// of it, then how it ended.
    fn result(
        &mut self,
        session: &SessionId,
        call: &ToolCall,
        message: &ToolResultMessage,
        output: &ToolOutput,
    ) {
        let kind = self.kind(&call.name);
        let held = self.announced.ran(session, &call.id);
        if held.is_none() {
            let entry = new_call(call, &kind, &self.cwd, ToolCallStatus::InProgress);
            self.tell.send(session, SessionUpdate::ToolCall(entry));
        }
        let mut fields = result_fields(
            &kind,
            message.is_error,
            &message.content,
            output.result.as_ref(),
            output.title.as_deref(),
        );
        // An ask put its own content on the call: a result that brings none
        // (an edit that went through) puts back what the call held, so the
        // card no longer says why it asked.
        if fields.content.is_none()
            && let Some(before) = held.and_then(Held::before_ask)
        {
            fields = fields.content(before);
        }
        let update = ToolCallUpdate::new(call.id.clone(), fields);
        self.tell
            .send(session, SessionUpdate::ToolCallUpdate(update));
    }
}
