//! How a resumed durable run goes on from its last record: the step it
//! stopped in is finished (the calls its stop left with no result answered,
//! or the answer it stopped after shown to the hooks) under the turn's time
//! cap, then the step loop goes on as usual.

use crate::{
    agent::{
        Agent, InputPart, TurnInput,
        turn::{QuietNudge, Turn, reprompted},
    },
    compaction::last_context_tokens,
    events::TurnOutcome,
    messages::{Message, Nudge, ToolCall},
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
        input: &TurnInput,
        t: &mut Turn<'_>,
    ) -> TurnOutcome {
        // The turn's one empty-reply re-prompt and one quiet nudge stay
        // spent across the resume (T92 review F5): a run stopped after one
        // landed does not get a second one for the same turn. Read from the
        // run's own messages, by the loop's marks: an earlier turn's are
        // that turn's.
        t.empty_reprompted = reprompted(&run.messages);
        t.quiet_nudge = QuietNudge::resumed(&run.messages);
        self.history.truncate(run.base);
        let unlanded = unlanded(&run.messages, input);
        let last = run.messages.last().cloned();
        self.history.extend(std::mem::take(&mut run.messages));
        // The guard was made before the run's messages came back, on a
        // history that may not hold them: its context is theirs.
        t.guard.set_context(last_context_tokens(&self.history));
        if let Some(rest) = unlanded {
            // The start landed and the input did not, or only its first
            // parts did (a stop between two parts' records): the turn never
            // reached the model. The rest lands now.
            self.add_input(&rest, t).await;
            return self.steps(t).await;
        }
        let Some(last) = last else {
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
            // The last answer landed and the run's end did not: the turn was
            // ending on its own, and the hooks may not have seen it. A tail
            // of [answer, its call's result] from before T92 (when a sole
            // EndTurn ended a turn) goes on here as ordinary history: the
            // next step's reply ends the turn.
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

/// The parts of `input` still to land when a run's `messages` are its
/// first parts and nothing else (each part lands as one message: a
/// sender's with no nudge, its text then the host's notes a blank line
/// apart ([`AgentHooks::attach_media`](crate::AgentHooks::attach_media));
/// a note as the loop's guard): the rest, possibly none. None when every
/// part landed, or when the messages are anything else: the turn went on
/// past its input, and a compaction in the run may have left fewer
/// messages than parts, none of them a part.
fn unlanded(messages: &[Message], input: &TurnInput) -> Option<TurnInput> {
    let parts = input.parts();
    if messages.len() >= parts.len() {
        return None;
    }
    let is_part = |(m, part): (&Message, &InputPart)| match (m, part) {
        (Message::User(u), InputPart::Message(text)) => {
            let noted = u.content.strip_prefix(text.as_str());
            u.nudge.is_none() && noted.is_some_and(|n| n.is_empty() || n.starts_with("\n\n"))
        }
        (Message::User(u), InputPart::Note(text)) => {
            u.nudge == Some(Nudge::Guard) && u.content == *text
        }
        _ => false,
    };
    messages
        .iter()
        .zip(parts)
        .all(is_part)
        .then(|| parts[messages.len()..].iter().cloned().collect())
}
