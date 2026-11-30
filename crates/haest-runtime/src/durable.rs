//! EXPERIMENTAL: durable turns (feature `durable`, the `durable` setting).
//! Every turn of main runs with [`Agent::run_durable`] under its own key,
//! kept in the session file by haest-durable; a resumed session whose last
//! turn never ended goes on with it first ([`Agent::resume_durable`]). A
//! turn that waits (haest-durable's Wait tool) goes on when its time comes
//! (the waker rings), when its event is sent ([`Durable::wake`]), or when a
//! message comes in first.

use std::io;

use haest_core::{
    Agent, EventSink, Message, StopReason, TurnOutcome,
    error::report,
    now_ms,
    run::{Alarm, RecordError, RunError, RunKey, RunOutcome, RunStoreRef, WakerRef},
};
use haest_durable::{DurableSession, MAX_PAYLOAD_BYTES, Waiting, Woken};
use serde_json::Value;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::{RuntimeHooks, WakeError};

/// The conversation's durable turns over its session file.
#[derive(Debug)]
pub(crate) struct Durable {
    session: DurableSession,
    /// Arms the time a waiting turn waits until.
    waker: WakerRef,
    /// Where an alarm rings, and where [`Self::alarm`] hears it.
    ring: UnboundedSender<RunKey>,
    rang: UnboundedReceiver<RunKey>,
    hooks: RuntimeHooks,
    /// The run whose alarm the waker holds now: disarmed once, when the
    /// wait ends or the conversation does.
    armed: std::sync::Mutex<Option<RunKey>>,
}

impl Durable {
    /// Durable turns over the session file `hooks` writes now, or None (with
    /// a warning) when the file cannot be read: the turns then run as plain
    /// ones. A turn that waits is armed on `waker`: one whose time passed
    /// while nothing ran goes on at once.
    pub(crate) async fn open(
        hooks: &RuntimeHooks,
        fs: &haest_core::fs::FsRef,
        waker: WakerRef,
    ) -> Option<Self> {
        let file = hooks.store();
        let id = file.session_id().to_string();
        let path = file.path().to_path_buf();
        let session = match DurableSession::open(fs.clone(), path, file, &id).await {
            Ok(session) => session,
            Err(e) => {
                hooks.warn(&format!(
                    "Durable turns are off: the session file cannot be read ({}).",
                    report(&e)
                ));
                return None;
            }
        };
        if let Some(key) = session.unfinished() {
            hooks.info(&format!(
                "Turn {key} of this session stopped part way: it goes on where it stopped."
            ));
        }
        let (ring, rang) = unbounded_channel();
        let durable = Self {
            session,
            waker,
            ring,
            rang,
            hooks: hooks.clone(),
            armed: std::sync::Mutex::default(),
        };
        if let Some(waiting) = durable.session.waiting() {
            let now = now_ms();
            let due = waiting.due(now);
            if due {
                hooks.info("This conversation waited, and its wait is over: it goes on.");
            } else {
                hooks.info(&format!("This conversation waits {}.", waiting.says(now)));
            }
            durable.arm(due);
        }
        Some(durable)
    }

    /// The store the agent keeps its runs in.
    pub(crate) fn store(&self) -> haest_durable::SessionRunStore {
        self.session.store().clone()
    }

    /// Whether a turn waits to be gone on with now: the last one of a
    /// resumed session, which never ended, or one whose wait is over.
    pub(crate) fn has_unfinished(&self) -> bool {
        self.session.unfinished().is_some()
            || self.session.waiting().is_some_and(|w| w.due(now_ms()))
    }

    /// The turn that stopped part way.
    pub(crate) fn unfinished(&self) -> Option<&RunKey> {
        self.session.unfinished()
    }

    /// What the conversation's last turn waits for, when it waits.
    pub(crate) fn waiting(&self) -> Option<&Waiting> {
        self.session.waiting()
    }

    /// Resolves when the alarm of the turn that waits rings and its time
    /// came by the wall clock. Cancel-safe. Never, while nothing waits.
    pub(crate) async fn alarm(&mut self) {
        loop {
            let Some(run) = self.rang.recv().await else {
                return std::future::pending().await;
            };
            match self.session.waiting() {
                Some(w) if w.run == run && w.due(now_ms()) => return,
                // Rung before its time (a host's waker, a clock that
                // stepped back): armed again, so it rings once more.
                Some(w) if w.run == run => self.arm(false),
                // The alarm of a wait that ended another way rings for nothing.
                _ => {}
            }
        }
    }

    /// `event` was sent with `payload`: the turn that waits for it goes on
    /// (recorded first, so a restart before it does keeps it). A payload
    /// over [`MAX_PAYLOAD_BYTES`] of JSON is refused.
    pub(crate) async fn wake(&mut self, event: &str, payload: Value) -> Result<(), WakeError> {
        let Some(waiting) = self.session.waiting() else {
            return Err(WakeError::NotWaiting);
        };
        if waiting.woken {
            return Err(WakeError::Woken);
        }
        if !waiting.waits_for(event) {
            return Err(WakeError::OtherEvent {
                event: event.to_string(),
                waits_for: waiting.event.clone(),
            });
        }
        let bytes = payload.to_string().len();
        if bytes > MAX_PAYLOAD_BYTES {
            let max = MAX_PAYLOAD_BYTES;
            return Err(WakeError::TooBig { bytes, max });
        }
        let woken = Woken::Event {
            event: event.to_string(),
            payload,
        };
        waiting.wake(&self.run_store(), woken).await?;
        // Its records say so now: read it back as woken, due at once. One
        // the file does not show was not taken, whatever the write said.
        let run = waiting.run.clone();
        self.session.waits(&run).await.map_err(WakeError::Read)?;
        if !self.session.waiting().is_some_and(|w| w.woken) {
            let lost = io::Error::other("the event is not in the session file");
            return Err(WakeError::Record(RecordError::Write(lost)));
        }
        Ok(())
    }

    /// A fresh session from now on (/clear): nothing waits.
    pub(crate) fn switch(&mut self, hooks: &RuntimeHooks) {
        self.session.take_waiting();
        self.disarm();
        let file = hooks.store();
        let id = file.session_id().to_string();
        let path = file.path().to_path_buf();
        self.session.switch(path, file, &id);
    }

    /// One turn of main on `input`. A turn that waits: once its wait is
    /// over it goes on first, then `input` as a turn of its own; before
    /// then, a non-empty `input` ends the wait early and goes on with it as
    /// the next thing the model reads, and an empty one runs nothing (the
    /// turn still waits). Else the turn that stopped part way goes on first,
    /// then `input` as a turn of its own (none when it is empty, or the
    /// resumed turn was interrupted).
    pub(crate) async fn turn(
        &mut self,
        agent: &mut Agent,
        input: &str,
        sink: &mut dyn EventSink,
    ) -> TurnOutcome {
        if let Some(waiting) = self.session.waiting().cloned() {
            let due = waiting.due(now_ms());
            if !due && input.is_empty() {
                return TurnOutcome::new(StopReason::Waiting);
            }
            self.session.take_waiting();
            self.disarm();
            if !due {
                if let Err(e) = waiting.wake(&self.run_store(), Woken::Message).await {
                    self.hooks
                        .warn(&format!("The wait's end was not recorded: {}", report(&e)));
                }
                agent.control().steer(input);
                let run = agent.resume_durable(&waiting.run, sink).await;
                return self.ended(&waiting.run, run).await;
            }
            let run = agent.resume_durable(&waiting.run, sink).await;
            let resumed = self.ended(&waiting.run, run).await;
            if input.is_empty()
                || matches!(
                    resumed.stop_reason,
                    StopReason::Aborted | StopReason::Waiting
                )
            {
                return resumed;
            }
        } else if let Some(key) = self.session.take_unfinished() {
            let run = agent.resume_durable(&key, sink).await;
            let resumed = self.ended(&key, run).await;
            if input.is_empty()
                || matches!(
                    resumed.stop_reason,
                    StopReason::Aborted | StopReason::Waiting
                )
            {
                return resumed;
            }
        }
        let key = self.session.next_key();
        let run = agent.run_durable(&key, input, sink).await;
        self.ended(&key, run).await
    }

    /// The run `key` ended so: as a turn's ending. One that waits is
    /// armed, and the human told what it waits for.
    async fn ended(&mut self, key: &RunKey, run: Result<RunOutcome, RunError>) -> TurnOutcome {
        let end = outcome(run, &self.hooks);
        if end.stop_reason != StopReason::Waiting {
            return end;
        }
        match self.session.waits(key).await {
            Ok(Some(waiting)) => {
                let says = waiting.says(now_ms());
                self.hooks.info(&format!("Waiting {says}."));
                self.arm(false);
            }
            Ok(None) => {}
            Err(e) => self.hooks.warn(&format!(
                "The turn waits, but the session file cannot be read: it is not armed ({}).",
                report(&e)
            )),
        }
        end
    }

    /// The waker armed with the time the turn that waits waits until. Its
    /// ring tells the human the wait is over, unless `said`: they were
    /// told so already (a resume whose wait was over when it opened).
    fn arm(&self, said: bool) {
        let Some(waiting) = self.session.waiting() else {
            return;
        };
        let Some(until) = waiting.until else {
            return;
        };
        let (ring, hooks) = (self.ring.clone(), self.hooks.clone());
        let alarm = Alarm::new(waiting.run.clone(), move |run| {
            if !said {
                (hooks.ui()).arrival("The wait is over: the conversation goes on.");
            }
            let _ = ring.send(run.clone());
        });
        self.waker.arm(until, alarm);
        let before = self.armed().replace(waiting.run.clone());
        if let Some(other) = before.filter(|r| *r != waiting.run) {
            self.waker.disarm(&other);
        }
    }

    /// The alarm the waker holds, disarmed: nothing rings for this
    /// conversation after, and what the alarm holds is let go of. Once: a
    /// second call has nothing to disarm.
    pub(crate) fn disarm(&self) {
        if let Some(run) = self.armed().take() {
            self.waker.disarm(&run);
        }
    }

    fn armed(&self) -> std::sync::MutexGuard<'_, Option<RunKey>> {
        // Only this file's code runs under the lock: poisoned is a bug here.
        self.armed.lock().expect("the armed alarm's lock poisoned")
    }

    fn run_store(&self) -> RunStoreRef {
        RunStoreRef::new(self.session.store().clone())
    }
}

/// The conversation ends: its alarm rings for nothing any more.
impl Drop for Durable {
    fn drop(&mut self) {
        self.disarm();
    }
}

/// `history` with the calls `open` (a waiting run's) open again: the
/// session file's replay answered them as interrupted, in memory only (the
/// file has no result for them). Only the results after the last answer go.
pub(crate) fn reopened(history: &[Message], open: &[String]) -> Vec<Message> {
    let last = (history.iter()).rposition(|m| matches!(m, Message::Assistant(_)));
    let tail = last.map_or(history.len(), |i| i + 1);
    let replayed = |m: &Message| matches!(m, Message::Tool(r) if open.contains(&r.tool_call_id));
    let mut kept = history[..tail].to_vec();
    kept.extend(history[tail..].iter().filter(|m| !replayed(m)).cloned());
    kept
}

/// One turn of main on `input`: through `durable` when the conversation's
/// turns are durable, else a plain [`Agent::run`].
pub(crate) async fn main_turn(
    agent: &mut Agent,
    durable: Option<&mut Durable>,
    input: &str,
    sink: &mut dyn EventSink,
) -> TurnOutcome {
    match durable {
        Some(durable) => durable.turn(agent, input, sink).await,
        None => agent.run(input, sink).await,
    }
}

/// A durable run's ending as a turn's; a run that could not start is said
/// to the human and ends as an error.
fn outcome(run: Result<RunOutcome, RunError>, hooks: &RuntimeHooks) -> TurnOutcome {
    match run {
        Ok(run) => {
            let mut end = TurnOutcome::new(run.stop_reason);
            end.error = run.error;
            end.limit = run.limit;
            end
        }
        Err(e) => {
            let why = report(&e);
            hooks.error(&format!("The turn did not run: {why}"));
            TurnOutcome::error(StopReason::Error, why)
        }
    }
}
