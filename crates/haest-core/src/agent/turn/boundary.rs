//! What lands after a step's tool calls: the step boundary, where the
//! guard's nudge and steering input ride in, or nothing when the step left
//! calls with no result (a suspend, the time cap) or the turn is out of time.

use tokio_util::sync::CancellationToken;

use super::{Turn, append};
use crate::{
    agent::{Agent, InputPart, TurnInput, control::Unread, delivery::suspended},
    events::{LoopEvent, TurnOutcome},
    media::user_message,
    messages::{Message, Nudge, StopReason, ToolCall, UserMessage},
    session::pending_calls,
    tool_batch::Redo,
};

/// Queued steering taken to land, its user messages built
/// ([`Agent::take_steering`]).
pub(in crate::agent) struct Landing {
    users: Vec<UserMessage>,
    unread: Unread,
}

impl Agent {
    /// `input` as user messages, each part its own, every message's media
    /// loaded before any lands: in history, then shown.
    pub(in crate::agent) async fn add_input(&mut self, input: &TurnInput, t: &mut Turn<'_>) {
        let users = self.user_inputs(input.parts(), &t.cut).await;
        self.land_users(users, None, t);
    }

    /// `parts` as the user messages they land as, in order: a sender's
    /// message with its media attached under the step's `cut`, haest's own
    /// note as the loop's own message ([`Nudge::Guard`]); not in history
    /// yet. Takes the token, not the turn: a `&Turn` is not `Send`, and a
    /// turn's future must be.
    async fn user_inputs(
        &self,
        parts: impl IntoIterator<Item = &InputPart>,
        cut: &CancellationToken,
    ) -> Vec<UserMessage> {
        let hooks = self.deps.shared().hooks();
        let mut users = Vec::new();
        for part in parts {
            users.push(match part {
                InputPart::Message(text) => user_message(text, hooks.as_ref(), cut).await,
                InputPart::Note(text) => UserMessage::nudged(text.clone(), Nudge::Guard),
            });
        }
        users
    }

    /// Queued steering input lands now, each input its own user message;
    /// false when none was taken ([`take_steering`](Self::take_steering)).
    pub(in crate::agent) async fn inject_queued(&mut self, t: &mut Turn<'_>) -> bool {
        let Some(steering) = self.take_steering(t).await else {
            return false;
        };
        self.land_steering(steering, t);
        true
    }

    /// Queued steering, taken once, every input's media attached, to land
    /// with no await between it and what lands before it. None when nothing
    /// is queued, the person stopped the turn, or the turn is out of time
    /// (it ends on the cap): the input stays queued for the caller, each
    /// input under its own receipt (the session driver gives it back), as
    /// it does when the step is dropped while the media loads.
    pub(in crate::agent) async fn take_steering(&mut self, t: &mut Turn<'_>) -> Option<Landing> {
        if self.reads_no_steering(t) {
            return None;
        }
        let unread = self.control.take_unread()?;
        let users = self.user_inputs(unread.parts(), &t.cut).await;
        // A stop or the cap that came while the media loaded: `unread`
        // goes back to the queue.
        (!self.reads_no_steering(t)).then_some(Landing { users, unread })
    }

    /// The person's stop, or the time cap: the turn reads no more steering.
    /// A host's suspend is neither: a stopped step that still reaches a
    /// boundary (its calls answered in a plain run, a text-only answer)
    /// lands what was steered by then, and a durable run's resume
    /// has it in the records. A step it parks short of one leaves it queued.
    fn reads_no_steering(&self, t: &Turn<'_>) -> bool {
        self.control.interrupted() || t.out_of_time()
    }

    /// `steering` from [`take_steering`](Self::take_steering) in history.
    pub(in crate::agent) fn land_steering(&mut self, steering: Landing, t: &mut Turn<'_>) {
        self.land_users(steering.users, Some(steering.unread), t);
    }

    /// `users` in history, in order, then each told: a sender's message as
    /// [`LoopEvent::User`], the loop's own as its notice
    /// ([`LoopEvent::Guard`]). The quiet nudge's notice waits for its reply
    /// instead, and is told with it only if the reply calls a tool
    /// (ending.rs). The `steering` they came from is marked landed once all
    /// are in history, before any is told, so a sink that panics on an
    /// event cannot queue it again.
    fn land_users(&mut self, users: Vec<UserMessage>, steering: Option<Unread>, t: &mut Turn<'_>) {
        for user in &users {
            append(
                &mut self.history,
                self.deps.shared().hooks().as_ref(),
                t.journal.as_ref(),
                Message::User(user.clone()),
            );
        }
        if let Some(steering) = steering {
            steering.landed();
        }
        for user in users {
            match user.nudge {
                None => t.sink.emit(LoopEvent::User { message: user }),
                Some(Nudge::Quiet) => {}
                Some(_) => t.sink.emit(LoopEvent::Guard { text: user.content }),
            }
        }
    }

    /// The loop's own nudge (`kind`) goes to the model as input, marked as
    /// the loop's ([`UserMessage::nudge`]); the human sees it as a notice,
    /// not as their own message ([`land_users`](Self::land_users)).
    pub(in crate::agent) fn inject_nudge(
        &mut self,
        text: Option<String>,
        kind: Nudge,
        t: &mut Turn<'_>,
    ) {
        let Some(text) = text else { return };
        self.land_users(vec![UserMessage::nudged(text, kind)], None, t);
    }

    /// The turn's thresholds at a step boundary: the reminders (the guard's
    /// nudge among them) reach the model as one input, warnings the human
    /// (through the host's hook), and the wind-down notice the model, once a
    /// turn.
    fn at_boundary(&mut self, t: &mut Turn<'_>) {
        let caps = self.turn_caps();
        let nudge = t.guard.nudge(&t.usage, caps.as_ref());
        self.inject_nudge(nudge, Nudge::Guard, t);
        for text in t.guard.warnings(&t.usage, caps.as_ref()) {
            self.deps.shared().hooks().on_warning(&text);
        }
        let notice = t.guard.wind_down_notice(&t.usage, caps.as_ref());
        self.inject_nudge(notice, Nudge::Guard, t);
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
