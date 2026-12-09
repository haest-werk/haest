//! What lands after a step's tool calls: the step boundary, where the
//! guard's nudge and steering input ride in, or nothing when the step left
//! calls with no result (a suspend, the time cap) or the turn is out of time.

use tokio_util::sync::CancellationToken;

use super::{Turn, append};
use crate::{
    agent::{Agent, control::Unread, delivery::suspended},
    events::{LoopEvent, TurnOutcome},
    media::user_message,
    messages::{Message, StopReason, ToolCall, UserMessage},
    session::pending_calls,
    tool_batch::Redo,
};

impl Agent {
    /// `text` as a user message, its media attached: in history, then shown.
    pub(in crate::agent) async fn add_user(&mut self, text: &str, t: &mut Turn<'_>) {
        let user = self.user_message(text, &t.cut).await;
        self.append_user(user, None, t);
    }

    /// Queued steering input becomes a user message now; false when there
    /// was none. Dropped before it landed (the time cap), it stays queued.
    /// A turn the person has stopped reads none: what was steered stays
    /// queued for the caller (the session driver gives it back). A host's
    /// suspend is not the person's stop: a durable run it parks lands its
    /// steering, so the resume has it in the records.
    ///
    /// The stop is read again once the media is loaded, right before the
    /// steering lands: one that came while it loaded leaves it queued too.
    pub(in crate::agent) async fn inject_queued(&mut self, t: &mut Turn<'_>) -> bool {
        if self.control.interrupted() {
            return false;
        }
        let Some(unread) = self.control.take_unread() else {
            return false;
        };
        let user = self.user_message(&unread.text(), &t.cut).await;
        if self.control.interrupted() {
            return false;
        }
        self.append_user(user, Some(unread), t);
        true
    }

    /// `text` as a user message, with whatever media the hooks find in it
    /// (`cut` stops their loading).
    async fn user_message(&self, text: &str, cut: &CancellationToken) -> UserMessage {
        user_message(text, self.deps.shared().hooks().as_ref(), cut).await
    }

    /// `user` in history, then shown. The `steering` it came from is marked
    /// landed in between, so a sink that panics on the event cannot queue
    /// it again.
    fn append_user(&mut self, user: UserMessage, steering: Option<Unread>, t: &mut Turn<'_>) {
        append(
            &mut self.history,
            self.deps.shared().hooks().as_ref(),
            t.journal.as_ref(),
            Message::User(user.clone()),
        );
        if let Some(steering) = steering {
            steering.landed();
        }
        t.sink.emit(LoopEvent::User { message: user });
    }

    /// The guard's nudge goes to the model as input; the human sees it as a
    /// notice, not as their own message.
    pub(in crate::agent) fn inject_nudge(&mut self, text: Option<String>, t: &mut Turn<'_>) {
        let Some(text) = text else { return };
        append(
            &mut self.history,
            self.deps.shared().hooks().as_ref(),
            t.journal.as_ref(),
            Message::user(text.clone()),
        );
        t.sink.emit(LoopEvent::Guard { text });
    }

    /// The turn's thresholds at a step boundary: the reminders (the guard's
    /// nudge among them) reach the model as one input, warnings the human
    /// (through the host's hook), and the wind-down notice the model, once a
    /// turn.
    fn at_boundary(&mut self, t: &mut Turn<'_>) {
        let caps = self.turn_caps();
        let nudge = t.guard.nudge(&t.usage, caps.as_ref());
        self.inject_nudge(nudge, t);
        for text in t.guard.warnings(&t.usage, caps.as_ref()) {
            self.deps.shared().hooks().on_warning(&text);
        }
        let notice = t.guard.wind_down_notice(&t.usage, caps.as_ref());
        self.inject_nudge(notice, t);
    }

    /// `calls` answered `why`, none run (a hook ended the turn before they
    /// ran, a stop dropped the step running them), unless the turn
    /// [`leaves_unanswered`](Self::leaves_unanswered) them.
    pub(in crate::agent) fn answer_unrun_unless_left(
        &mut self,
        calls: &[ToolCall],
        why: &str,
        t: &mut Turn<'_>,
    ) {
        if !self.leaves_unanswered(t) {
            self.answer_unrun(calls, why, t);
        }
    }

    /// Whether a call the turn stopped with no result stays so: a suspended
    /// durable run's resume runs it, as after a kill, and a turn out of time
    /// answers it as cut ([`after_race`](Self::after_race)). Read as late as
    /// it can be: a stop may still land after.
    fn leaves_unanswered(&self, t: &Turn<'_>) -> bool {
        suspended(t.journal.is_some(), &t.cancel, &self.control) || t.out_of_time()
    }

    /// `redo` (a resumed durable run's) and `calls` run, then the step
    /// boundary ([`after_tools`](Self::after_tools)). How the turn ends (a
    /// call waits), or None to go on.
    pub(in crate::agent) async fn tools_then_boundary(
        &mut self,
        redo: &[Redo],
        calls: &[ToolCall],
        t: &mut Turn<'_>,
    ) -> Option<TurnOutcome> {
        self.run_tools(redo, calls, t).await;
        if t.waiting {
            return Some(TurnOutcome::new(StopReason::Waiting));
        }
        self.after_tools(t).await;
        None
    }

    /// The step boundary after a model call's tool results: the turn's
    /// thresholds ([`at_boundary`](Self::at_boundary)), then queued steering.
    /// A resumed durable run (durable.rs) ends its replayed step here too.
    ///
    /// Skipped when the batch left a call with no result (a suspend, the
    /// time cap), as the history says: a stop that lands after the batch
    /// broke cannot change that. Skipped too when the turn is out of time:
    /// it ends on the cap. Steering waits in the queue.
    pub(in crate::agent) async fn after_tools(&mut self, t: &mut Turn<'_>) {
        if !pending_calls(&self.history).is_empty() || t.out_of_time() {
            return;
        }
        let before = t.journal.is_some().then(|| t.counts());
        self.at_boundary(t);
        self.inject_queued(t).await;
        // Each result of the batch wrote the counts as it landed: a boundary
        // that changed none (it told nobody anything) has nothing to add.
        if before.is_some_and(|before| before != t.counts()) {
            t.record_turn();
        }
    }
}
