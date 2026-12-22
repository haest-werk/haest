//! Main's events on their way to the host's sink ([`TakenIn`]).

use haest_code::BackgroundCode;
use haest_core::{EventSink, LoopEvent, Message};
use haest_tools::{JobHub, SubagentHub};

use crate::{RuntimeHooks, inbox::Letters};

/// Main's events on their way to the host's sink: each user message main
/// takes in goes to the subagent hub, the job hub and the programs in the
/// background first ([`SubagentHub::taken_in`], [`JobHub::taken_in`],
/// [`BackgroundCode::taken_in`]), so a durable background answer it holds
/// is noted handed, a durable program's result done with, and a durable
/// run's job's end told, only once main has it. So does whoever follows a
/// text of the inbox ([`Letters::read`]).
///
/// An event whose message the session file holds names it by its number
/// there ([`EventSink::emit_numbered`]): the loop writes messages, then
/// emits their events in the same order (one step's input can be several
/// messages written before the first event), so an event is the oldest
/// waiting message that says the same (an answer that was never sent is
/// emitted, never written).
pub(super) struct TakenIn<'a> {
    pub(super) hooks: &'a RuntimeHooks,
    pub(super) subagents: &'a SubagentHub,
    pub(super) jobs: Option<&'a JobHub>,
    pub(super) programs: Option<&'a BackgroundCode>,
    pub(super) letters: Letters,
    /// Whose rules may listen (`on: session`).
    #[cfg(feature = "automations")]
    pub(super) automations: Option<&'a crate::automations::Automations>,
    pub(super) sink: &'a mut dyn EventSink,
}

impl TakenIn<'_> {
    /// The number of the message `ev` put in the session file; None for an
    /// event that put none.
    fn number_of(&self, ev: &LoopEvent) -> Option<u64> {
        let holds_message = matches!(
            ev,
            LoopEvent::User { .. }
                | LoopEvent::Assistant { .. }
                | LoopEvent::ToolResult { .. }
                | LoopEvent::Guard { .. }
        );
        if !holds_message {
            return None;
        }
        self.hooks
            .take_numbered(|message| says_the_same(ev, message))
    }
}

/// Whether `ev` is the event of `message`.
fn says_the_same(ev: &LoopEvent, message: &Message) -> bool {
    match (ev, message) {
        (LoopEvent::User { message }, Message::User(written)) => message == written,
        (LoopEvent::Assistant { message }, Message::Assistant(written)) => message == written,
        (LoopEvent::ToolResult { message, .. }, Message::Tool(written)) => message == written,
        (LoopEvent::Guard { text }, Message::User(written)) => {
            written.nudge.is_some() && written.content == *text && written.media.is_empty()
        }
        _ => false,
    }
}

#[warn(clippy::missing_trait_methods)]
impl EventSink for TakenIn<'_> {
    fn emit(&mut self, ev: LoopEvent) {
        if let LoopEvent::User { message } = &ev {
            self.letters.read(&message.content);
            self.subagents.taken_in(&message.content);
            if let Some(jobs) = self.jobs {
                jobs.taken_in(&message.content);
            }
            if let Some(programs) = self.programs {
                programs.taken_in(&message.content);
            }
        }
        #[cfg(feature = "automations")]
        if let Some(automations) = self.automations {
            automations.heard(&ev);
        }
        match self.number_of(&ev) {
            Some(number) => self.sink.emit_numbered(ev, number),
            None => self.sink.emit(ev),
        }
    }

    /// Main's loop numbers nothing itself: the number is the session
    /// file's, so this one is taken as [`emit`](Self::emit) takes any.
    fn emit_numbered(&mut self, ev: LoopEvent, number: u64) {
        let _ = number;
        self.emit(ev);
    }
}
