//! What lands after a step's tool calls: the step boundary, where the
//! guard's nudge and steering input ride in, or nothing when the step left
//! calls with no result (a suspend, the time cap) or the turn is out of time.

use tokio_util::sync::CancellationToken;

use super::{Turn, append};
use crate::{
    agent::{Agent, control::Unread, delivery::suspended},
    events::{LoopEvent, TurnOutcome},
    media::user_message,
    messages::{Message, Nudge, StopReason, ToolCall, UserMessage},
    session::pending_calls,
    tool_batch::Redo,
};

/// Queued steering taken to land, its user message built
/// ([`Agent::take_steering`]).
pub(in crate::agent) struct Landing {
    user: UserMessage,
    unread: Unread,
}

impl Agent {
    /// `text` as a user message, its media attached: in history, then shown.
    pub(in crate::agent) async fn add_user(&mut self, text: &str, t: &mut Turn<'_>) {
        let user = self.user_input(text, &t.cut).await;
        self.land_user(user, None, t);
    }

    /// `text` as the user message it lands as, its media attached under the
    /// step's `cut`; not in history yet. Takes the token, not the turn: a
    /// `&Turn` is not `Send`, and a turn's future must be.
    pub(super) async fn user_input(&self, text: &str, cut: &CancellationToken) -> UserMessage {
        user_message(text, self.deps.shared().hooks().as_ref(), cut).await
    }

    /// Queued steering input becomes a user message now; false when none
    /// was taken ([`take_steering`](Self::take_steering)).
    pub(in crate::agent) async fn inject_queued(&mut self, t: &mut Turn<'_>) -> bool {
        let Some(steering) = self.take_steering(t).await else {
            return false;
        };
        self.land_steering(steering, t);
        true
    }

    /// Queued steering, taken once, its media attached, to land with no
    /// await between it and what lands before it. None when nothing is
    /// queued, the person stopped the turn, or the turn is out of time (it
    /// ends on the cap): the input stays queued for the caller, each input
    /// under its own receipt (the session driver gives it back), as it does
    /// when the step is dropped while the media loads.
    pub(in crate::agent) async fn take_steering(&mut self, t: &mut Turn<'_>) -> Option<Landing> {
        if self.reads_no_steering(t) {
            return None;
        }
        let unread = self.control.take_unread()?;
        let user = self.user_input(&unread.text(), &t.cut).await;
        // A stop or the cap that came while the media loaded: `unread`
        // goes back to the queue.
        (!self.reads_no_steering(t)).then_some(Landing { user, unread })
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
        self.land_user(steering.user, Some(steering.unread), t);
    }

    /// `user` in history, then shown. The `steering` it came from is marked
    /// landed in between, so a sink that panics on the event cannot queue it
    /// again.
    pub(super) fn land_user(
        &mut self,
        user: UserMessage,
        steering: Option<Unread>,
        t: &mut Turn<'_>,
    ) {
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

    /// The loop's own nudge (`kind`) goes to the model as input, marked as
    /// the loop's ([`UserMessage::nudge`]); the human sees it as a notice,
    /// not as their own message. The quiet nudge's notice waits for its
    /// reply instead, and is told with it only if the reply calls a tool
    /// (ending.rs).
    pub(in crate::agent) fn inject_nudge(
        &mut self,
        text: Option<String>,
        kind: Nudge,
        t: &mut Turn<'_>,
    ) {
        let Some(text) = text else { return };
        append(
            &mut self.history,
            self.deps.shared().hooks().as_ref(),
            t.journal.as_ref(),
            Message::User(UserMessage::nudged(text.clone(), kind)),
        );
        if kind != Nudge::Quiet {
            t.sink.emit(LoopEvent::Guard { text });
        }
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
