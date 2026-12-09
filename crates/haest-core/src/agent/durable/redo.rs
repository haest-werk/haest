//! How a resumed durable run goes on from its last record: the step it
//! stopped in is finished (the calls its stop left with no result answered,
//! or the answer it stopped after shown to the hooks) under the turn's time
//! cap, then the step loop goes on as usual.

use crate::{
    agent::{Agent, turn::Turn},
    compaction::last_context_tokens,
    events::{END_TURN, TurnOutcome},
    messages::{Message, StopReason, ToolCall},
    run::{ReplayedRun, call_records, finished},
    session::INTERRUPTED,
    tool::ResumeCall,
    tool_batch::{Redo, tool_batches},
    tool_exec::ToolIndex,
};

impl Agent {
    /// Go on with `run` from its last record, on `input` when the input
    /// never landed.
    pub(super) async fn resume(
        &mut self,
        mut run: ReplayedRun,
        input: &str,
        t: &mut Turn<'_>,
    ) -> TurnOutcome {
        self.history.truncate(run.base);
        let last = run.messages.last().cloned();
        self.history.extend(std::mem::take(&mut run.messages));
        // The guard was made before the run's messages came back, on a
        // history that may not hold them: its context is theirs.
        t.guard.set_context(last_context_tokens(&self.history));
        let Some(last) = last else {
            // The start landed and the input did not: the turn never began.
            self.add_user(input, t).await;
            return self.steps(t).await;
        };
        // A resumed turn says nothing to the model about the stop. A note
        // telling it would go in here, after the redone calls' results.
        // Under the time cap as any step: a resume past it runs nothing.
        let caps = self.turn_caps();
        let raced = t.in_time(caps).race(self.finish_step(&run, &last, t)).await;
        if let Some(end) = self.after_race(raced, t) {
            return end;
        }
        self.steps(t).await
    }

    /// The step `run` stopped in, `last` its last message, finished: how
    /// the turn ends (a hook's end, a call that waits again), or None to go
    /// on.
    async fn finish_step(
        &mut self,
        run: &ReplayedRun,
        last: &Message,
        t: &mut Turn<'_>,
    ) -> Option<TurnOutcome> {
        if run.pending.is_empty() {
            // A sole EndTurn's result landed, then the run stopped before
            // its end. The result lands after the hook let the end through,
            // or with steering that took the hook's place, and that lands
            // right after it with no await between (turn/explicit_end.rs).
            // So a result alone means the hook saw the answer: finishing
            // needs no hook and no model call.
            if self.explicit_end_turn
                && self.end_turn_offered()
                && let Some(end) = self.replayed_explicit_end()
            {
                return Some(end);
            }
            // The last answer landed and the run's end did not: the turn was
            // ending on its own, and the hooks may not have seen it.
            return match last {
                Message::Assistant(a)
                    if a.tool_calls().next().is_none() && finished(a.stop_reason) =>
                {
                    self.answered(a, t).await
                }
                _ => None,
            };
        }
        // None of the answer's calls has a result: the records do not say
        // whether the host's hook returned before the stop, and the calls
        // must not run unseen. A call of the first batch may have run.
        if let Message::Assistant(answer) = last
            && let Some(end) = self.ask_after_model_call(answer, t).await
        {
            self.answer_unrun_unless_left(&run.pending, INTERRUPTED, t);
            return Some(end);
        }
        let (redo, rest) = self.redo_plan(run);
        self.tools_then_boundary(&redo, &rest, t).await
    }

    /// The explicit end a replayed history already holds: its last two messages
    /// are one assistant answer whose only call is `EndTurn` and that call's
    /// successful result. None otherwise.
    fn replayed_explicit_end(&self) -> Option<TurnOutcome> {
        let mut tail = self.history.iter().rev();
        let Message::Tool(result) = tail.next()? else {
            return None;
        };
        let Message::Assistant(answer) = tail.next()? else {
            return None;
        };
        let mut calls = answer.tool_calls();
        let call = calls.next()?;
        if calls.next().is_some() || call.name != END_TURN || result.is_error {
            return None;
        }
        if result.tool_call_id != call.id {
            return None;
        }
        let status = result.content.parse().ok()?;
        Some(TurnOutcome {
            end_status: Some(status),
            ..TurnOutcome::new(StopReason::EndTurn)
        })
    }

    /// What to do with each call of `run` that has no result. Results land
    /// in call order and the loop flushes before every batch with side
    /// effects, so the first batch of pending calls may have run (each
    /// follows its tool's [`Tool::on_resume_call`](crate::Tool::on_resume_call), given the records it
    /// and its inner calls wrote, or is reported when its tool is gone); a later batch with side effects cannot have started, and a
    /// later read-only one is safe to run again: they run as usual.
    fn redo_plan(&self, run: &ReplayedRun) -> (Vec<Redo>, Vec<ToolCall>) {
        let pending = &run.pending;
        let tools = ToolIndex::new(self.deps.tools().callable());
        let first = tool_batches(pending, &tools).first().map_or(0, Vec::len);
        let redo = pending[..first]
            .iter()
            .map(|call| {
                // Its own, and its inner calls' (`<id>.<n>`), in this run.
                let records = call_records(&run.records, &run.key, &call.id);
                Redo {
                    call: call.clone(),
                    // A tool that is gone now (its MCP server did not
                    // start) was there when the call was cut off: the call
                    // may have run, and is said so.
                    how: tools
                        .get(&call.name)
                        .map_or(Ok(ResumeCall::Report), |t| t.on_resume_call(call, &records)),
                    records: records.into(),
                }
            })
            .collect();
        (redo, pending[first..].to_vec())
    }
}
