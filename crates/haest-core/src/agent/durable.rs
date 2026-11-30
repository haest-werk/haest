//! [`Agent::run_durable`]: one turn kept in a run store, so a turn stopped
//! part way goes on where it stopped ([`crate::run`]).

use std::time::Instant;

use crate::{
    agent::{Agent, call_ids::CallIds, control::Running, turn::Turn},
    events::{EventSink, Forward, TurnOutcome},
    messages::{Message, StopReason, ToolCall, ToolResultMessage},
    run::{
        Journal, ReplayedRun, RunEnd, RunError, RunKey, RunOutcome, Served, ToolRecord, finished,
        input_hash,
    },
    session::{INTERRUPTED, split_pending},
    tool::ResumeCall,
    tool_batch::{Redo, tool_batches},
    tool_exec::ToolIndex,
};

impl Agent {
    /// One human turn as a durable run under `key`, kept in
    /// [`SharedDeps::run_store`](crate::SharedDeps::run_store) ([`crate::run`]).
    ///
    /// | The store has for `key` | This does |
    /// |---|---|
    /// | nothing | runs the turn as [`Agent::run`] does, writing its records ([`Served::Fresh`]) |
    /// | a run with this input that never ended | resumes it ([`Served::Resumed`]) |
    /// | a run with this input that ended | returns its result, and emits nothing: no model call, no tool, no spend ([`Served::Stored`]) |
    ///
    /// A fresh or resumed turn emits its events as [`Agent::run`] does, from
    /// where it goes on: what ran before the stop is not emitted again, and
    /// its messages do not reach [`AgentHooks::on_message`](crate::AgentHooks::on_message)
    /// again. Its [`TurnEnd`](crate::LoopEvent::TurnEnd) usage, like the
    /// outcome's, includes what the run spent before the stop. The host's
    /// hooks are asked as [`Agent::run`] asks them; a resumed turn may ask
    /// [`after_model_call`](crate::AgentHooks::after_model_call) and
    /// [`before_turn_end`](crate::AgentHooks::before_turn_end) again about the
    /// answer it stopped after (those hooks say when).
    ///
    /// The run starts on the agent's history as it is (a call a dropped turn
    /// left without a result answered first, as [`Agent::run`] answers it),
    /// and keeps only its own messages; to resume, hand the agent the history
    /// it had when the run started. A history that holds the run's messages after that is cut back
    /// to it (the run's records are the authority on them).
    ///
    /// A turn that ends on its own (an answer, a cap), or that the human
    /// interrupted ([`AgentControl::abort`](crate::AgentControl::abort)), is
    /// finished: a second start returns it. One that ends with an error, or
    /// that a host suspended ([`AgentControl::suspend`](crate::AgentControl::suspend))
    /// to go on later, is not: a second start goes on from where it stopped. The run's records have
    /// landed in the store when this returns.
    ///
    /// # Errors
    ///
    /// Nothing is written and no event emitted on an error:
    /// [`RunError::NoStore`] with no run store, [`RunError::InputMismatch`]
    /// when `key` was started with another input, [`RunError::HistoryMismatch`]
    /// when the agent's history does not begin with the one the run started
    /// on, [`RunError::TurnRunning`] from inside a running turn, and
    /// [`RunError::Store`] when the store cannot load the run.
    ///
    /// # Examples
    ///
    /// ```
    /// # #[cfg(feature = "testing")]
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), haest_core::run::RunError> {
    /// use haest_core::{
    ///     Agent, AgentDeps, AgentOptions, LoopEvent, SharedDeps, ShutWorkspace, Tools,
    ///     run::{MemoryRunStore, RunError, RunKey, Served},
    ///     testing::{ScriptedProvider, text_answer},
    /// };
    ///
    /// let provider = ScriptedProvider::new([text_answer("Report sent.")]);
    /// let shared = SharedDeps::new(provider.resolver(), "/", ShutWorkspace);
    /// let deps = AgentDeps::new(shared, Tools::new(), "").with_run_store(MemoryRunStore::new());
    /// let mut agent = Agent::new(deps, AgentOptions::new("scripted:m"));
    /// let key = RunKey::new("report-2026-11-16");
    /// let mut events = Vec::<LoopEvent>::new();
    ///
    /// let first = agent.run_durable(&key, "send the report", &mut events).await?;
    /// assert_eq!(first.served, Served::Fresh);
    ///
    /// // The same job again: the stored result, and the model is not asked.
    /// let again = agent.run_durable(&key, "send the report", &mut events).await?;
    /// assert_eq!((again.served, again.text.as_str()), (Served::Stored, "Report sent."));
    /// assert_eq!(provider.requests().len(), 1);
    ///
    /// // The same key for another job is refused.
    /// let other = agent.run_durable(&key, "delete the report", &mut events).await;
    /// assert!(matches!(other, Err(RunError::InputMismatch { .. })));
    /// # Ok(())
    /// # }
    /// # #[cfg(not(feature = "testing"))]
    /// # fn main() {}
    /// ```
    pub async fn run_durable(
        &mut self,
        key: &RunKey,
        input: &str,
        sink: &mut (impl EventSink + ?Sized),
    ) -> Result<RunOutcome, RunError> {
        self.run_durable_on(key, Some(input), &mut Forward(sink))
            .await
    }

    /// The durable run `key` the store holds, gone on with whatever its
    /// input was: [`run_durable`](Self::run_durable) for a host that kept
    /// the key and not the input (a host resuming the last run of a session
    /// file, [`last_session_run`](crate::run::last_session_run)). A run that
    /// ended returns its result ([`Served::Stored`]), one that never did goes
    /// on ([`Served::Resumed`]), as `run_durable` does.
    ///
    /// # Errors
    ///
    /// [`RunError::NothingToResume`] when the store has no run under `key`,
    /// or one whose input never landed (there is no turn to go on with);
    /// otherwise as [`run_durable`](Self::run_durable), but never
    /// [`RunError::InputMismatch`].
    ///
    /// # Examples
    ///
    /// ```
    /// # #[cfg(feature = "testing")]
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), haest_core::run::RunError> {
    /// use haest_core::{
    ///     Agent, AgentDeps, AgentOptions, LoopEvent, SharedDeps, ShutWorkspace, Tools,
    ///     run::{MemoryRunStore, RunError, RunKey, Served},
    ///     testing::{ScriptedProvider, text_answer},
    /// };
    ///
    /// let provider = ScriptedProvider::new([text_answer("done")]);
    /// let shared = SharedDeps::new(provider.resolver(), "/", ShutWorkspace);
    /// let deps = AgentDeps::new(shared, Tools::new(), "").with_run_store(MemoryRunStore::new());
    /// let mut agent = Agent::new(deps, AgentOptions::new("scripted:m"));
    /// let key = RunKey::new("job-1");
    ///
    /// let never = agent.resume_durable(&key, &mut Vec::<LoopEvent>::new()).await;
    /// assert!(matches!(never, Err(RunError::NothingToResume { .. })));
    ///
    /// agent.run_durable(&key, "do it", &mut Vec::<LoopEvent>::new()).await?;
    /// let again = agent.resume_durable(&key, &mut Vec::<LoopEvent>::new()).await?;
    /// assert_eq!((again.served, again.text.as_str()), (Served::Stored, "done"));
    /// # Ok(())
    /// # }
    /// # #[cfg(not(feature = "testing"))]
    /// # fn main() {}
    /// ```
    pub async fn resume_durable(
        &mut self,
        key: &RunKey,
        sink: &mut (impl EventSink + ?Sized),
    ) -> Result<RunOutcome, RunError> {
        self.run_durable_on(key, None, &mut Forward(sink)).await
    }

    /// [`run_durable`](Self::run_durable) and
    /// [`resume_durable`](Self::resume_durable) (no `input`), compiled once.
    async fn run_durable_on(
        &mut self,
        key: &RunKey,
        input: Option<&str>,
        sink: &mut dyn EventSink,
    ) -> Result<RunOutcome, RunError> {
        let store = self
            .deps
            .shared()
            .run_store()
            .cloned()
            .ok_or(RunError::NoStore)?;
        let started = Instant::now();
        let cancel = self
            .control
            .begin()
            .map_err(|_running| RunError::TurnRunning)?;
        let _running = Running(self.control.clone());
        let stored = (store.load(key).await).map_err(|source| RunError::Store {
            key: key.clone(),
            source,
        })?;
        let nothing = || RunError::NothingToResume { key: key.clone() };
        let (stored, input) = match (stored, input) {
            (None, None) => return Err(nothing()),
            (None, Some(input)) => (None, input.to_string()),
            (Some(run), given) => {
                if let Some(given) = given.map(input_hash)
                    && run.input_hash != given
                {
                    return Err(RunError::InputMismatch {
                        key: key.clone(),
                        stored: run.input_hash,
                        given,
                    });
                }
                if let Some(end) = &run.end {
                    return Ok(RunOutcome::served(end.clone(), Served::Stored));
                }
                // With no input, a run whose input never landed has no turn to go on with.
                let input = match given {
                    Some(input) => input.to_string(),
                    None if run.messages.is_empty() => return Err(nothing()),
                    None => String::new(),
                };
                self.check_base(&run)?;
                (Some(run), input)
            }
        };
        let input = input.as_str();
        // The run answers its open calls now, or a fresh one starts after them.
        self.holds_open = false;
        // Spent between turns (a compaction the human asked for) belongs to no turn.
        self.take_side_spend();
        let journal = Journal::new(key.clone(), store.sink(key));
        let mut guard = self.guard();
        let restored = stored.as_ref().and_then(|r| r.turn.clone());
        if let Some(state) = &restored {
            guard.restore(state);
        }
        let usage = restored.map(|s| s.usage).unwrap_or_default();
        let mut turn = Turn::new(cancel, guard, sink).journaled(journal.clone(), usage);
        if let Some(run) = &stored {
            turn.call_ids = CallIds::of(&run.records);
        }
        let (base, served, end) = match stored {
            None => {
                // A resumed run answers its own pending calls (`resume`);
                // a fresh one starts on a history every provider takes.
                self.answer_dropped_calls();
                let base = self.history.len();
                journal.started(&input_hash(input), base);
                self.add_user(input, &mut turn).await;
                (base, Served::Fresh, self.steps(&mut turn).await)
            }
            Some(run) => (
                run.base,
                Served::Resumed,
                self.resume(run, input, &mut turn).await,
            ),
        };
        let end = turn.finish(end, started);
        // A run that waits holds its open calls open until it goes on.
        self.holds_open = end.stop_reason == StopReason::Waiting;
        let end = RunEnd {
            stop_reason: end.stop_reason,
            error: end.error,
            text: self.run_text(base),
            usage: turn.usage().clone(),
            limit: end.limit,
        };
        // The human's interrupt ends the run too; a run suspended, like
        // one killed, a resume goes on with.
        let interrupted = end.stop_reason == StopReason::Aborted && self.control.interrupted();
        if finished(end.stop_reason) || interrupted {
            journal.ended(end.clone());
        }
        // The run is over: a record that did not land is the store's to
        // tell (a session file's goes to the host's error handler), and a
        // resume reads what did.
        let _ = journal.flush().await;
        Ok(RunOutcome::served(end, served))
    }

    /// EXPERIMENTAL: hold the calls the last answer left open: between turns
    /// nothing answers them, so a compaction (the human's, or one before the
    /// prompt cache expires) leaves them open for the run that waits on them
    /// to answer when it goes on. Its summary request reads them as still
    /// open, in that request only. A durable run that ends
    /// [`Waiting`](StopReason::Waiting) holds them itself; a host that finds
    /// a waiting run in a new process (its session file read back) calls
    /// this before anything else runs. The next run, durable or not, or a
    /// [`replace_history`](Self::replace_history) lets go of them.
    pub fn hold_open_calls(&mut self) {
        self.holds_open = true;
    }

    /// EXPERIMENTAL: whether the calls the last answer left open are held
    /// open ([`hold_open_calls`](Self::hold_open_calls)).
    pub fn holds_open_calls(&self) -> bool {
        self.holds_open
    }

    /// The history as a request outside the loop sends it (a compaction's
    /// summary): a call held open answered, in this copy only, as still
    /// open, so every provider takes it.
    pub(crate) fn history_to_send(&self) -> std::borrow::Cow<'_, [Message]> {
        if !self.holds_open {
            return std::borrow::Cow::Borrowed(&self.history);
        }
        let repaired = split_pending(self.history.clone());
        let mut messages = repaired.messages;
        messages.extend(
            repaired
                .pending
                .into_iter()
                .map(|c| Message::Tool(still_open(c))),
        );
        std::borrow::Cow::Owned(messages)
    }

    /// The agent's history must begin with the one `run` started on.
    fn check_base(&self, run: &ReplayedRun) -> Result<(), RunError> {
        let found = self.history.len();
        let fits = found == run.base
            || (found > run.base && run.messages.first() == Some(&self.history[run.base]));
        if fits {
            return Ok(());
        }
        Err(RunError::HistoryMismatch {
            key: run.key.clone(),
            base: run.base,
            found,
        })
    }

    /// Go on with `run` from its last record: answer the calls that have no
    /// result, then the step loop as usual.
    async fn resume(&mut self, mut run: ReplayedRun, input: &str, t: &mut Turn<'_>) -> TurnOutcome {
        self.history.truncate(run.base);
        let Some(last) = run.messages.last().cloned() else {
            // The start landed and the input did not: the turn never began.
            self.add_user(input, t).await;
            return self.steps(t).await;
        };
        self.history.extend(std::mem::take(&mut run.messages));
        // A resumed turn says nothing to the model about the stop. A note
        // telling it would go in here, after the redone calls' results.
        if !run.pending.is_empty() {
            // None of the answer's calls has a result: the records do not say
            // whether the host's hook returned before the stop, and the calls
            // must not run unseen. A call of the first batch may have run.
            if let Message::Assistant(answer) = &last
                && let Some(end) = self.ask_after_model_call(answer, t).await
            {
                self.answer_unrun(&run.pending, INTERRUPTED, t);
                return end;
            }
            let (redo, rest) = self.redo_plan(&run);
            self.run_tools(&redo, &rest, t).await;
            // A call that waits again (a wait whose time has not come).
            if t.waiting {
                return TurnOutcome::new(StopReason::Waiting);
            }
            self.after_tools(t).await;
        } else if let Message::Assistant(a) = &last
            && a.tool_calls().next().is_none()
            && finished(a.stop_reason)
        {
            // The last answer landed and the run's end did not: the turn was
            // ending on its own, and the hooks may not have seen it.
            if let Some(end) = self.answered(a, t).await {
                return end;
            }
        }
        self.steps(t).await
    }

    /// What to do with each call of `run` that has no result. Results land
    /// in call order and the loop flushes before every batch with side
    /// effects, so the first batch of pending calls may have run (each
    /// follows its tool's [`Tool::on_resume_call`](crate::Tool::on_resume_call), given the records it
    /// wrote, or is reported when its tool is gone); a later batch with side effects cannot have started, and a
    /// later read-only one is safe to run again: they run as usual.
    fn redo_plan(&self, run: &ReplayedRun) -> (Vec<Redo>, Vec<ToolCall>) {
        let pending = &run.pending;
        let tools = ToolIndex::new(self.deps.tools().callable());
        let first = tool_batches(pending, &tools).first().map_or(0, Vec::len);
        let redo = pending[..first]
            .iter()
            .map(|call| {
                let key = run.key.effect_key(&call.id);
                let records: Vec<ToolRecord> = (run.records.iter())
                    .filter(|r| r.key == key)
                    .cloned()
                    .collect();
                Redo {
                    call: call.clone(),
                    // A tool that is gone now (its MCP server did not
                    // start) was there when the call was cut off: the call
                    // may have run, and is said so.
                    how: tools
                        .get(&call.name)
                        .map_or(Ok(ResumeCall::Report), |t| t.on_resume_call(call, &records)),
                }
            })
            .collect();
        (redo, pending[first..].to_vec())
    }

    /// The text of the run's last answer. The run's messages start at `base`
    /// unless a compaction since cut the history shorter.
    fn run_text(&self, base: usize) -> String {
        let run = self.history.get(base..).unwrap_or(&self.history);
        run.iter()
            .rev()
            .find_map(|m| match m {
                Message::Assistant(a) => Some(a.text()),
                _ => None,
            })
            .unwrap_or_default()
    }
}

pub(super) mod cut;
#[cfg(test)]
mod tests;

/// What a request outside the loop reads for a call held open: it has no
/// result yet.
fn still_open(call: ToolCall) -> ToolResultMessage {
    ToolResultMessage {
        tool_call_id: call.id,
        tool_name: call.name,
        content: STILL_OPEN.into(),
        is_error: false,
        media: Vec::new(),
    }
}

/// The text of [`still_open`].
pub(crate) const STILL_OPEN: &str =
    "No result yet: this call is still open, and the turn waits on it.";
