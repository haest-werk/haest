//! The inside of one turn: steps and model calls. The step boundary, where
//! steering input and the guard's nudge ride in, is in boundary.rs; the
//! race against the turn's time cap, in in_time.rs. The tools a step runs
//! are answered in delivery.rs; what the loop asks the host's hooks, in
//! hooks.rs.

use std::time::Instant;

use tokio_util::sync::CancellationToken;

use super::{PrefixSize, request::LoopRequest, tool_changes::says_something};
use crate::{
    agent::Agent,
    agent::hooks::settle,
    caps::estimate_request_parts,
    deps::AgentHooks,
    error::report,
    events::{END_TURN, EventSink, LoopEvent, TurnOutcome},
    guard::TurnGuard,
    messages::{AssistantMessage, Message, StopReason, ToolCall, Usage},
    remedy::Limit,
    run::{Journal, finished},
    session::{INTERRUPTED, interrupted, pending_calls, split_pending},
    tool::ToolOutput,
    tool_batch::{Answer, Replacement},
    tool_exec::{CANCELLED, error_assistant},
};

mod boundary;
mod in_time;
mod journaled;
mod stream;

pub(super) use in_time::timed_out;

/// What a call of an answer is told when the turn ends before it ran, the
/// turn not cancelled (a hook's error).
const NOT_RUN: &str = "Not run: the turn ended before this tool call ran.";

/// How many text-only answers the explicit-end policy sends back to the
/// model before it accepts an implicit end.
const EXPLICIT_END_RETRIES: u8 = 2;

/// What the model reads after a text-only answer under the explicit-end
/// policy. Fixed: the only thing that decides the next answer is the model.
const END_TURN_NUDGE: &str = "No tool call was made. If the work for this turn is done, call EndTurn with a status. \
     If it is not, make the calls it needs. A turn ends only on a successful EndTurn call.";

/// What the EndTurn call of a mixed answer is told: it never runs.
pub(super) const MIXED_END_TURN: &str = "EndTurn must be the only call in the answer. It was not run: make \
     the other calls first, then end the turn with EndTurn alone.";

/// One running turn's state.
pub(super) struct Turn<'s> {
    /// The turn's own stop: an abort, or a host's suspend.
    pub(super) cancel: CancellationToken,
    /// What the step's work (its model call, hooks and tools) is cancelled
    /// with: `cancel`, or the time cap reached mid-step ([`in_time`]).
    pub(super) cut: CancellationToken,
    /// Cancelled when the time cap cut the step: the turn ends capped on
    /// time, and a tool's stop is final ([`ToolContext::final_stop`](crate::ToolContext::final_stop)).
    pub(super) out_of_time: CancellationToken,
    pub(super) usage: Usage,
    pub(super) guard: TurnGuard,
    pub(super) sink: &'s mut dyn EventSink,
    /// A durable run's records (durable.rs); None for a plain turn.
    pub(super) journal: Option<Journal>,
    /// The cap that refused the model call this step made, if one did: the
    /// turn's ending names it.
    refused_by: Option<Limit>,
    /// A call answered that the turn waits (a durable run only): it ends
    /// [`StopReason::Waiting`] once the step's tools are done.
    pub(super) waiting: bool,
    /// Text-only answers sent back under the explicit-end policy so far.
    explicit_end_retries: u8,
    /// The latest model request offered the model `EndTurn`: the policy is
    /// judged on what the model was shown, not on what the tool source holds
    /// by the time the answer is read.
    end_offered: bool,
}

impl<'s> Turn<'s> {
    pub(super) fn new(
        cancel: CancellationToken,
        guard: TurnGuard,
        sink: &'s mut dyn EventSink,
    ) -> Self {
        Self {
            cut: cancel.child_token(),
            out_of_time: CancellationToken::new(),
            cancel,
            usage: Usage::default(),
            guard,
            sink,
            journal: None,
            refused_by: None,
            waiting: false,
            explicit_end_retries: 0,
            end_offered: false,
        }
    }

    /// What the turn has spent so far.
    pub(super) fn usage(&self) -> &Usage {
        &self.usage
    }

    /// The `TurnEnd` event, then the same ending for the caller, with the
    /// meter the turn wound down on, when it did.
    pub(super) fn finish(&mut self, mut end: TurnOutcome, started: Instant) -> TurnOutcome {
        end.wound_down = self.guard.winding();
        let took = started.elapsed().as_millis() as u64;
        (self.sink).emit(LoopEvent::turn_end(end.clone(), self.usage.clone(), took));
        end
    }
}

/// History grows here only: every message also goes to the persistence hook,
/// and in a durable run to its journal.
pub(super) fn append(
    messages: &mut Vec<Message>,
    hooks: &dyn AgentHooks,
    journal: Option<&Journal>,
    msg: Message,
) {
    hooks.on_message(&msg);
    if let Some(j) = journal {
        j.message(&msg);
    }
    messages.push(msg);
}

impl Agent {
    /// Every call in history with no result answered as interrupted, as a
    /// replayed log is: a turn dropped mid-tool, or a history handed in that
    /// ends there, left calls every provider refuses. The last answer's are
    /// appended like any message (the persistence hook records them); an
    /// earlier one, only in a history a host handed in, is answered in place.
    /// A result without its call, only in a history a host handed in, is
    /// dropped, as a replayed log's is. The last answer's calls stay open
    /// while the agent holds them ([`Agent::hold_open_calls`]).
    pub(crate) fn answer_dropped_calls(&mut self) {
        let repaired = split_pending(std::mem::take(&mut self.history));
        self.history = repaired.messages;
        if self.holds_open {
            return;
        }
        for call in repaired.pending {
            append(
                &mut self.history,
                self.deps.shared().hooks().as_ref(),
                None,
                Message::Tool(interrupted(call)),
            );
        }
    }

    /// How a turn that began ends on `end`, and whether it is over: a plain
    /// turn always is, a durable run when it finished or the human
    /// interrupted it ([`AgentControl::abort`](crate::AgentControl::abort)),
    /// whatever it ended on.
    ///
    /// A stop that cut the turn short names its ending: an error under the
    /// turn's own stop (the human's, or a host's
    /// [`suspend`](crate::AgentControl::suspend)), or a call that waits
    /// under the human's, ends [`StopReason::Aborted`] with no error, so
    /// whoever reads the ending sees the stop; a suspended run still waits.
    /// A turn that ended on its own (an answer, a cap, a refusal) keeps its
    /// ending. The error dropped stays only where it was told: a model call
    /// that went out keeps its failed answer in history and its
    /// [`LoopEvent::Assistant`]; a call refused before it went out (a
    /// request too big to send, a model that does not resolve) is in that
    /// event only; a hook's error the stop overtook is told nowhere, as
    /// when the stop cuts the hook itself.
    ///
    /// A turn that is over has each call it left open answered
    /// [`INTERRUPTED`], since nothing goes on with them; a durable run that
    /// is not (a suspend, an error, a call that waits) leaves them to the
    /// run. Then the view is published and the `TurnEnd` emitted.
    ///
    /// The stop is read once, here: one that lands after (a sink's, on
    /// `TurnEnd`) cannot make a run that leaves calls open count as over.
    pub(super) fn end_turn(
        &mut self,
        mut end: TurnOutcome,
        t: &mut Turn<'_>,
        started: Instant,
    ) -> (TurnOutcome, bool) {
        // Only abort() and suspend() fire the turn's own token (a time cap
        // cuts `t.cut`); abort() marks the stop the human's before it fires.
        let stopped = t.cancel.is_cancelled();
        let interrupted = self.control.interrupted();
        let cut_short = match end.stop_reason {
            StopReason::Error => stopped || interrupted,
            StopReason::Waiting => interrupted,
            _ => false,
        };
        if cut_short {
            end = TurnOutcome::new(StopReason::Aborted);
        }
        let over = t.journal.is_none() || finished(end.stop_reason) || interrupted;
        if over {
            let open = pending_calls(&self.history);
            self.answer_unrun(&open, INTERRUPTED, t);
        }
        self.publish();
        (t.finish(end, started), over)
    }

    /// A turn stops on its own before a model call, every tool call already
    /// answered, or when its time cap cuts a step ([`in_time`]).
    pub(super) async fn steps(&mut self, t: &mut Turn<'_>) -> TurnOutcome {
        loop {
            if t.cancel.is_cancelled() {
                return TurnOutcome::new(StopReason::Aborted);
            }
            let caps = self.turn_caps();
            if let Some(over) = t.guard.stop(&t.usage, caps.as_ref()) {
                return over.into();
            }
            let raced = t.in_time(caps).race(self.step(t)).await;
            if let Some(end) = self.after_race(raced, t) {
                return end;
            }
        }
    }

    /// One model call and the tools it asked for. How the turn ends, or None to go on.
    async fn step(&mut self, t: &mut Turn<'_>) -> Option<TurnOutcome> {
        if let Some(end) = self.ask_before_model_call(t).await {
            return Some(end);
        }
        let msg = self.call_model(t).await;
        t.usage += &msg.usage;
        t.guard.called(&msg.usage);
        t.record_turn();
        if matches!(msg.stop_reason, StopReason::Error | StopReason::Aborted) {
            return Some(TurnOutcome {
                error: msg.error_message,
                limit: t.refused_by.take(),
                error_kind: msg.error_kind,
                ..TurnOutcome::new(msg.stop_reason)
            });
        }
        self.answered(&msg, t).await
    }

    /// The rest of a step once `answer` landed in history: the host's look at
    /// it, then its tools, or the turn's end. How the turn ends, or None to go
    /// on. A resumed durable run (durable.rs) whose run stopped after an
    /// answer without tool calls goes on here.
    pub(super) async fn answered(
        &mut self,
        answer: &AssistantMessage,
        t: &mut Turn<'_>,
    ) -> Option<TurnOutcome> {
        let calls: Vec<ToolCall> = answer.tool_calls().cloned().collect();
        if let Some(end) = self.ask_after_model_call(answer, t).await {
            let why = if t.cancel.is_cancelled() {
                CANCELLED
            } else {
                NOT_RUN
            };
            self.answer_unrun_unless_left(&calls, why, t);
            return Some(end);
        }
        if calls.is_empty() {
            // Steered input joins the turn here, as it does under the
            // implicit end, and in place of the protocol nudge: the model
            // has something new to answer, and no retry is spent.
            if self.explicit_end_turn && t.end_offered && self.inject_queued(t).await {
                return None;
            }
            if self.bounce_without_end_turn(answer, t) {
                return None;
            }
            let mut ended = TurnOutcome::new(answer.stop_reason);
            ended.ended_without_end_turn = self.explicit_end_turn
                && t.end_offered
                && answer.stop_reason == StopReason::EndTurn
                && t.explicit_end_retries >= EXPLICIT_END_RETRIES
                && t.guard.winding().is_none();
            return self.at_turn_end(ended, t).await;
        }
        if self.explicit_end_turn
            && t.end_offered
            && let [end] = calls.as_slice()
            && end.name == END_TURN
        {
            return self.at_explicit_end(end.clone(), t).await;
        }
        if self.explicit_end_turn && t.end_offered && calls.iter().any(|c| c.name == END_TURN) {
            let replacing = Replacement {
                call_ids: calls
                    .iter()
                    .filter(|c| c.name == END_TURN)
                    .map(|c| c.id.clone())
                    .collect(),
                output: ToolOutput::error(MIXED_END_TURN),
            };
            self.run_tools_replacing(&[], &calls, &replacing, t).await;
            if t.waiting {
                return Some(TurnOutcome::new(StopReason::Waiting));
            }
            self.after_tools(t).await;
            return None;
        }
        self.tools_then_boundary(&[], &calls, t).await
    }

    /// Whether the tool source offers `EndTurn` now. A policy with no tool to
    /// end with would bounce every turn for a call the model cannot make; a
    /// running turn judges it on its last request instead
    /// (`Turn::end_offered`), a resume before any request on this.
    pub(super) fn end_turn_offered(&self) -> bool {
        self.deps
            .tools()
            .tools()
            .iter()
            .any(|t| t.name() == END_TURN)
    }

    /// A text-only answer under the explicit-end policy: send it back with the
    /// fixed nudge while the turn has retries left, unless it ended as a
    /// refusal, was cut, or is winding down. Returns whether the turn goes on.
    fn bounce_without_end_turn(&mut self, answer: &AssistantMessage, t: &mut Turn<'_>) -> bool {
        if !(self.explicit_end_turn && t.end_offered)
            || t.cut.is_cancelled()
            || t.guard.winding().is_some()
            || answer.stop_reason != StopReason::EndTurn
        {
            return false;
        }
        if t.explicit_end_retries >= EXPLICIT_END_RETRIES {
            return false;
        }
        t.explicit_end_retries += 1;
        self.inject_nudge(Some(END_TURN_NUDGE.to_string()), t);
        true
    }

    /// The sole call of a successful explicit end: the tool runs, so a bad call
    /// is an ordinary error the model reads; then the host is asked while the
    /// assistant answer is still the last message in history; then the result
    /// lands and the turn ends, or the hook's continuation starts the next
    /// step. It does not enter the ordinary post-tool boundary, but input
    /// steered meanwhile is read first: the turn goes on with it.
    async fn at_explicit_end(&mut self, call: ToolCall, t: &mut Turn<'_>) -> Option<TurnOutcome> {
        let ctx = self.tool_context(t);
        let output = self.run_one(&call, ctx).await;
        if output.is_error {
            self.land(
                Answer {
                    call,
                    output,
                    duration_ms: 0,
                },
                t,
            );
            if t.cut.is_cancelled() {
                return Some(TurnOutcome::new(StopReason::Aborted));
            }
            self.after_tools(t).await;
            return None;
        }
        let status = call
            .input
            .get("status")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse().ok());
        let outcome = TurnOutcome {
            end_status: status,
            wound_down: t.guard.winding(),
            ..TurnOutcome::new(StopReason::EndTurn)
        };
        // Input steered while this answer streamed is read in this turn, as
        // at an implicit end: the result lands, the text after it, and the
        // model answers again. The host is not asked about an end that did
        // not happen. A turn that cannot read it (stopped, out of time)
        // ends here, the input left queued.
        if self.control.queued() > 0 {
            self.land(
                Answer {
                    call,
                    output,
                    duration_ms: 0,
                },
                t,
            );
            return if self.inject_queued(t).await {
                None
            } else {
                Some(outcome)
            };
        }
        let cancel = t.cut.clone();
        let hooks = self.deps.shared().hooks().clone();
        // The call is open while the host is asked: a compaction it runs
        // must keep it open, not answer it as interrupted.
        let was_held = std::mem::replace(&mut self.holds_open, true);
        let ran = hooks.before_turn_end(self, &outcome, &cancel).await;
        self.holds_open = was_held;
        let spent = self.take_side_spend();
        let next = match settle(ran, &spent, t) {
            Err(end) => {
                // A cancel cut the call before it answered; a hook's error
                // came after the tool ran, so its real result is what lands.
                if end.stop_reason == StopReason::Aborted {
                    self.answer_unrun_unless_left(std::slice::from_ref(&call), CANCELLED, t);
                } else {
                    self.land(
                        Answer {
                            call,
                            output,
                            duration_ms: 0,
                        },
                        t,
                    );
                }
                return Some(end);
            }
            Ok(next) => next,
        };
        self.land(
            Answer {
                call,
                output,
                duration_ms: 0,
            },
            t,
        );
        match next {
            Some(text) => {
                self.add_user(&text, t).await;
                None
            }
            None => Some(outcome),
        }
    }

    async fn call_model(&mut self, t: &mut Turn<'_>) -> AssistantMessage {
        // What the call is about to read, for a view (a side question
        // asked while it runs); the answer is published once it lands.
        self.publish();
        let resolved = match self.deps.shared().models().resolve(&self.model_spec) {
            Ok(r) => r,
            Err(e) => return refuse(&self.model_spec, &report(&e), t),
        };
        let LoopRequest { mut req, change } = (self.basis())
            .request(&resolved, &self.history, t.cut.clone())
            .await;
        // Sized before it is announced: a request too big to send never
        // went out, so no ModelStart says it did.
        let parts = estimate_request_parts(&req.system, &req.messages, req.sent_tools());
        if let Some(too_big) = t.guard.too_big(parts.total, self.turn_caps().as_ref()) {
            t.refused_by = too_big.limit;
            return refuse(resolved.model(), &too_big.text, t);
        }
        t.end_offered = req.sent_tools().iter().any(|tool| tool.name == END_TURN);
        t.sink.emit(LoopEvent::ModelStart {
            provider: resolved.provider().id().to_string(),
            model: resolved.model().to_string(),
        });
        let baseline = req.tool_baseline.clone();
        self.plan_cache(&mut req);
        self.cache.last_plan = Some(req.cache.clone());
        let sent_at = self.deps.shared().clock().now_ms();
        let msg = t.stream(&resolved, req, &mut self.call_ids).await;
        if !matches!(msg.stop_reason, StopReason::Error | StopReason::Aborted) {
            // Measured with its own request: a failed call leaves the last
            // answered call's pair.
            self.prefix = Some(PrefixSize::answered(parts, &msg.usage));
            self.cache.answered(sent_at);
            self.cache.tool_baseline = baseline.map(|tools| (self.model_spec.clone(), tools));
            // Recorded with its answer, right before it: a call that failed
            // records nothing, and the next one sends the change again.
            if let Some(change) = change.filter(|_| says_something(&msg)) {
                append(
                    &mut self.history,
                    self.deps.shared().hooks().as_ref(),
                    t.journal.as_ref(),
                    Message::ToolChange(change),
                );
            }
        }
        append(
            &mut self.history,
            self.deps.shared().hooks().as_ref(),
            t.journal.as_ref(),
            Message::Assistant(msg.clone()),
        );
        self.publish();
        self.show_calls(&msg, t);
        t.sink.emit(LoopEvent::Assistant {
            message: msg.clone(),
        });
        msg
    }

    /// Each call of `msg` told to the host as its tool shows it, before the
    /// answer that holds the calls.
    fn show_calls(&self, msg: &AssistantMessage, t: &mut Turn<'_>) {
        let tools = self.deps.tools().callable();
        for call in msg.tool_calls() {
            let (kind, canonical) = tools.get(&call.name).map_or_else(
                || (UNKNOWN_KIND.to_string(), call.input.clone()),
                |tool| (tool.kind().to_string(), tool.canonical_input(&call.input)),
            );
            t.sink.emit(LoopEvent::ToolCallShown {
                id: call.id.clone(),
                kind,
                canonical,
            });
        }
    }
}

/// The kind of a call of a tool that is not there.
const UNKNOWN_KIND: &str = "agent.unknown";

/// A model call that never went out: shown, NOT appended -- nothing was sent,
/// and history must stay replayable.
fn refuse(model: &str, error: &str, t: &mut Turn<'_>) -> AssistantMessage {
    let msg = error_assistant(model, error);
    t.sink.emit(LoopEvent::Assistant {
        message: msg.clone(),
    });
    msg
}
