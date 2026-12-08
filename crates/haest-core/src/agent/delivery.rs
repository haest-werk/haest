//! Where a turn's tool calls are answered: run in batches ([`Agent::run_tools`]),
//! or answered without running when the turn ends before they ran
//! ([`Agent::answer_unrun`]). Every answer lands through one [`Delivery`].

use std::{io, path::Path};

use tokio_util::sync::CancellationToken;

use crate::{
    agent::{
        Agent, AgentControl,
        turn::{Turn, append, timed_out},
    },
    caps::TurnCaps,
    deps::AgentHooks,
    events::{EventSink, LoopEvent},
    guard::TurnGuard,
    messages::{Message, ToolCall, Usage},
    run::Journal,
    tool::{Attempt, ToolContext, ToolOutput},
    tool_batch::{Answer, Redo, Replacement, redo_calls, run_tool_batches},
    tool_exec::{ToolIndex, run_call, tool_result_message},
};

impl Agent {
    /// `calls` run (read-only ones in parallel batches), their results landing in
    /// call order. `replacing` answers one call without running it.
    async fn run_tools_inner(
        &mut self,
        redo: &[Redo],
        calls: &[ToolCall],
        replacing: Option<&Replacement>,
        t: &mut Turn<'_>,
    ) {
        let caps = self.turn_caps();
        let ctx = self.tool_context(t);
        let tools = ToolIndex::new(self.deps.tools().callable());
        let (mut delivery, usage) = self.delivery(caps, t);
        redo_calls(redo, &tools, &ctx, usage, &mut delivery).await;
        run_tool_batches(calls, &tools, &ctx, usage, &mut delivery, replacing).await;
    }

    /// Read-only calls run in parallel batches (tool_batch.rs); results still land
    /// in CALL order -- history, the guard's repeat count and the transcript all
    /// read them that way -- each one as soon as every call before it has answered.
    ///
    /// `redo` is a resumed durable run's (durable.rs): calls that may have run
    /// before the stop, answered one by one by their tool's `OnResume` before `calls`.
    pub(super) async fn run_tools(&mut self, redo: &[Redo], calls: &[ToolCall], t: &mut Turn<'_>) {
        self.run_tools_inner(redo, calls, None, t).await;
    }

    /// The context one call runs under, for the tool that answers it.
    pub(in crate::agent) fn tool_context(&mut self, t: &Turn<'_>) -> ToolContext {
        let caps = self.turn_caps();
        ToolContext {
            cwd: self.deps.shared().cwd().to_path_buf(),
            cancel: t.cut.clone(),
            workspace: self.deps.shared().workspace().clone(),
            services: self.deps.shared().services().clone(),
            context_room_tokens: None,
            tool_call_id: None,
            subagent: self.deps.subagent().map(str::to_string),
            spill_dir: self.deps.shared().spill_dir().map(Path::to_path_buf),
            run_key: t.journal.as_ref().map(|j| j.key().clone()),
            journal: t.journal.clone(),
            attempt: Attempt::First,
            records: std::sync::Arc::new([]),
            turn_time_left: t.guard.time_left(caps.as_ref()),
            wind_down: t.guard.wind_down_watch(&t.usage, caps),
            program: false,
            // Cut at the time cap, nothing goes on with a call: its stop is final.
            final_stop: Some(t.out_of_time.clone()),
        }
    }

    /// One call run on its own, without landing its answer: the explicit-end
    /// path needs the result before the `before_turn_end` hook sees it, so a
    /// bad call never ends the turn.
    pub(super) async fn run_one(&mut self, call: &ToolCall, mut ctx: ToolContext) -> ToolOutput {
        let tools = ToolIndex::new(self.deps.tools().callable());
        ctx.tool_call_id = Some(call.id.clone());
        run_call(&tools, call, &ctx).await
    }

    /// One answer landed through the normal delivery path.
    pub(super) fn land(&mut self, answer: Answer, t: &mut Turn<'_>) {
        let caps = self.turn_caps();
        let (mut delivery, usage) = self.delivery(caps, t);
        delivery.answer(answer, usage);
    }

    /// One answer replaced before its call runs, for the explicit-end
    /// policy's mixed-call rejection.
    pub(in crate::agent) async fn run_tools_replacing(
        &mut self,
        redo: &[Redo],
        calls: &[ToolCall],
        replacing: &Replacement,
        t: &mut Turn<'_>,
    ) {
        self.run_tools_inner(redo, calls, Some(replacing), t).await;
    }

    /// Each of `calls` answered with the error `why`, none run: the turn ends
    /// before they ran, and every call keeps its result so the history can be
    /// sent again.
    pub(super) fn answer_unrun(&mut self, calls: &[ToolCall], why: &str, t: &mut Turn<'_>) {
        let caps = self.turn_caps();
        let (mut delivery, usage) = self.delivery(caps, t);
        for call in calls {
            let answer = Answer {
                call: call.clone(),
                output: ToolOutput::error(why),
                duration_ms: 0,
            };
            delivery.answer(answer, usage);
        }
    }

    /// Where this turn's tool answers land, and the turn's usage beside it.
    fn delivery<'a>(
        &'a mut self,
        caps: Option<TurnCaps>,
        t: &'a mut Turn<'_>,
    ) -> (Delivery<'a>, &'a mut Usage) {
        let Turn {
            cancel,
            out_of_time,
            usage,
            guard,
            sink,
            journal,
            waiting,
            ..
        } = t;
        let delivery = Delivery {
            caps,
            cancel,
            out_of_time,
            control: &self.control,
            guard,
            messages: &mut self.history,
            hooks: self.deps.shared().hooks().as_ref(),
            journal: journal.as_ref(),
            sink: &mut **sink,
            waiting,
        };
        (delivery, usage)
    }
}

/// Where the loop's tool answers land: the guard, history, the sink, and a
/// durable run's journal.
pub(crate) struct Delivery<'a> {
    caps: Option<TurnCaps>,
    /// The turn's own stop ([`Turn::cancel`]).
    cancel: &'a CancellationToken,
    /// Fired when the time cap cut the step ([`Turn::out_of_time`]).
    out_of_time: &'a CancellationToken,
    control: &'a AgentControl,
    guard: &'a mut TurnGuard,
    messages: &'a mut Vec<Message>,
    hooks: &'a dyn AgentHooks,
    journal: Option<&'a Journal>,
    sink: &'a mut dyn EventSink,
    /// A call answered that the turn waits ([`ToolOutput::waits`]).
    waiting: &'a mut bool,
}

/// What a call that would wait is told outside a durable run.
const CANNOT_WAIT: &str = "This turn cannot wait: it is not a durable run.";

impl Delivery<'_> {
    /// Whether no call starts now, the calls not started left with no
    /// result: one answered that the turn waits (they run when it goes on),
    /// a host suspended this durable run (the turn cancelled, and not by
    /// the human's interrupt: the resume's redo plan answers them, as after
    /// a kill), or the time cap cut the step ([`timed_out`]: the turn
    /// answers them).
    pub(crate) fn stopped(&self) -> bool {
        *self.waiting || self.suspended() || timed_out(self.out_of_time, self.cancel)
    }

    /// Whether a host suspended this durable run ([`stopped`](Self::stopped)).
    fn suspended(&self) -> bool {
        suspended(self.journal.is_some(), self.cancel, self.control)
    }

    /// Whether `output` lands nothing: it asks to stay open
    /// ([`ToolOutput::open_if_suspended`]) and the run was suspended. The
    /// call is left with no result, as a kill leaves it, and its spend with
    /// it: the resume's answer carries it.
    pub(crate) fn leaves_open(&self, output: &ToolOutput) -> bool {
        output.open_if_suspended && self.suspended()
    }

    /// Tokens the next batch may add to the context; read once per batch, after
    /// every answer before it was delivered. None = uncapped.
    pub(crate) fn room(&self) -> Option<u64> {
        self.guard.room(self.caps.as_ref())
    }

    /// One answer, in CALL order; `usage` is the turn's, this answer's spend folded in.
    ///
    /// An answer that waits lands nothing in a durable run: the call stays
    /// open, and the turn ends waiting once its batch is done. Outside one it
    /// is answered with an error.
    pub(crate) fn answer(&mut self, mut a: Answer, usage: &Usage) {
        if a.output.waits {
            if self.journal.is_some() {
                *self.waiting = true;
                return;
            }
            a.output = ToolOutput::error(CANNOT_WAIT);
        }
        self.land_answer(a, usage);
    }

    /// The one place a tool result lands: history, the guard, the journal and
    /// the sink.
    fn land_answer(&mut self, a: Answer, usage: &Usage) {
        self.guard.answered(&a.call, &a.output);
        let result = tool_result_message(&a.call, &a.output);
        append(
            self.messages,
            self.hooks,
            self.journal,
            Message::Tool(result.clone()),
        );
        if let Some(j) = self.journal {
            j.turn(self.guard.state(usage));
        }
        self.sink.emit(LoopEvent::ToolResult {
            call: a.call,
            message: result,
            output: a.output,
            duration_ms: a.duration_ms,
        });
    }

    /// Awaited before a batch that holds a call with side effects, so the
    /// intent lands first: a durable run's records, then the host's own flush.
    /// An error when a durable run's records did not land: the batch must
    /// not run, or a restart could not tell that it did.
    pub(crate) async fn before_effects(&mut self) -> io::Result<()> {
        if let Some(j) = self.journal {
            j.flush().await?;
        }
        self.hooks.before_effects().await;
        Ok(())
    }
}

/// Whether a durable run (`durable`) was suspended: its turn cancelled, and
/// not by the human's interrupt ([`AgentControl::suspend`]).
pub(super) fn suspended(durable: bool, cancel: &CancellationToken, control: &AgentControl) -> bool {
    durable && cancel.is_cancelled() && !control.interrupted()
}
