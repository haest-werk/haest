//! EXPERIMENTAL: durable turns (feature `durable`, the `durable` setting).
//! Every turn of main runs with [`Agent::run_durable`] under its own key,
//! kept in the session file by haest-durable; a resumed session whose last
//! turn never ended goes on with it first ([`Agent::resume_durable`]). A
//! turn that waits (haest-durable's Wait tool) goes on when its time comes
//! (the waker rings), when its event is sent ([`Durable::wake`]), or when a
//! message comes in first.

use haest_code::{BackgroundCode, CodeTool};
use haest_core::{
    Agent, AgentControl, EventSink, Message, StopReason, TurnOutcome, WorkspaceRef,
    error::report,
    now_ms,
    run::{RunError, RunKey, RunOutcome, RunStore, RunStoreRef, ToolRecord, WakerRef},
    tool::ToolContext,
};
use haest_durable::{DurableSession, MAX_PAYLOAD_BYTES, Waiting, Woken};
use haest_tools::{DurableJobs, JobHub, SubagentHub};
use serde_json::Value;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::{RuntimeHooks, WakeError, hooks::begin_turn, main_input::MainInput};

mod alarm;

/// A failed [`DurableSession::wake`] in this crate's words: the two
/// states keep their variants, never disguised as a disk failure.
fn wake_failed(error: haest_durable::Wake) -> WakeError {
    match error {
        haest_durable::Wake::AlreadyWoken => WakeError::Woken,
        haest_durable::Wake::NotWaiting => WakeError::NotWaiting,
        haest_durable::Wake::OtherEvent { event, waits_for } => {
            WakeError::OtherEvent { event, waits_for }
        }
        haest_durable::Wake::Unknown => WakeError::Unknown,
        haest_durable::Wake::Write(error) => WakeError::Record(error),
        // Fail closed: an outcome this haest does not know is not
        // taken as known, so its sender is not told to resend blind.
        _ => WakeError::Unknown,
    }
}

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
    /// The last turn this process ran stopped without ending (suspended,
    /// failed, waiting): a resume goes on with it.
    stopped_open: bool,
    /// The last turn this process ran was suspended ([`Self::suspended`]).
    suspended: bool,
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
            stopped_open: false,
            suspended: false,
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

    /// Whether the conversation's last turn is not over: it stopped part
    /// way (in this process or before it, and was not gone on with) or it
    /// waits. A resume goes on with it, so its background jobs run on.
    pub(crate) fn turn_open(&self) -> bool {
        self.stopped_open || self.session.unfinished().is_some() || self.session.waiting().is_some()
    }

    /// Whether the last turn this process ran was suspended (a host stopped
    /// it to go on with it later: [`AgentControl::suspend`](haest_core::AgentControl::suspend))
    /// and its run is still open. It stays the conversation's last turn, so
    /// a resume goes on with it: no turn of main's own starts on top of it,
    /// until the human's next turn (which starts after it, as after an
    /// error). A turn that waits is not suspended: a message ends its wait.
    pub(crate) fn suspended(&self) -> bool {
        self.suspended
    }

    /// Where the session's durable background jobs keep their files.
    pub(crate) fn jobs(&self) -> DurableJobs {
        DurableJobs::new(self.session.store().dir().join("jobs"))
    }

    /// The tool records of every run of a resumed session, read once for
    /// everything a resume takes on (its jobs, subagents and Code
    /// programs); None, with a warning, when they cannot be read: nothing
    /// is taken on then.
    pub(crate) async fn earlier_records(&self) -> Option<Vec<ToolRecord>> {
        match self.session.store().tool_records().await {
            Ok(records) => Some(records),
            Err(e) => {
                self.hooks.warn(&format!(
                    "The background jobs, subagents and Code programs of this session's earlier runs were not looked for: its records cannot be read ({}).",
                    report(&e)
                ));
                None
            }
        }
    }

    /// Take on the background jobs an earlier process of this session
    /// started (haest-tools' [`JobHub::adopt`]), from the session's
    /// `records`; the human is told which run on and which ended meanwhile
    /// (the model hears of the ended ones through the inbox).
    pub(crate) async fn adopt_jobs(
        &self,
        records: &[ToolRecord],
        jobs: &JobHub,
        workspace: &WorkspaceRef,
    ) {
        let adopted = jobs.adopt(records, workspace, &self.run_store()).await;
        for job in &adopted.running {
            self.hooks.info(&format!(
                "Background job {} still runs: watched again ({}).",
                job.id, job.command
            ));
        }
        for job in &adopted.ended {
            self.hooks.info(&format!(
                "Background job {} {} while haest was not running ({}).",
                job.id,
                job.state(),
                job.command
            ));
        }
        for job in &adopted.told_again {
            self.hooks.info(&format!(
                "Background job {} {} before haest stopped, and the model had not heard: it is told again ({}).",
                job.id,
                job.state(),
                job.command
            ));
        }
    }

    /// The subagents an earlier process of a resumed session left part way
    /// (haest-tools' [`SubagentHub::adopt`]), from the session's `records`:
    /// each background one goes on from its own run, and the human is told
    /// which. A foreground one goes on with its turn.
    pub(crate) fn adopt_subagents(&self, records: &[ToolRecord], hub: &SubagentHub) {
        for name in hub.adopt(records, &self.run_store()) {
            self.hooks.info(&format!(
                "Subagent {name} goes on where it stopped, in the background."
            ));
        }
    }

    /// The Code programs in the background an earlier process of a resumed
    /// session left (haest-code's [`CodeTool::adopt`]), from the session's
    /// `records`: one still running then runs again under its id, in a
    /// context made from `ctx`; one that had ended, or cannot be run again,
    /// has its result handed on. The human is told which went which way.
    pub(crate) fn adopt_programs(
        &self,
        records: &[ToolRecord],
        code: &CodeTool,
        ctx: &ToolContext,
    ) {
        let adopted = code.adopt(records, &self.run_store(), ctx);
        for id in &adopted.running {
            self.hooks.info(&format!(
                "Code program {id} goes on where it stopped, in the background: it runs again from the start, and a subagent call it made that ended answers from its record."
            ));
        }
        for id in &adopted.ended {
            self.hooks.info(&format!(
                "Code program {id} had ended before haest stopped, and the model had not heard: its result is handed on again."
            ));
        }
        for id in &adopted.cut {
            self.hooks.info(&format!(
                "Code program {id} was cut off when haest stopped, and is not run again (it made a call that cannot be matched): what its records say is handed on as its result."
            ));
        }
    }

    /// Once every record of a subagent's run has landed (each keeps a file
    /// of its own beside the session file).
    pub(crate) async fn flush_runs(&self) {
        if let Err(e) = self.session.store().flush_runs().await {
            self.hooks.warn(&format!(
                "A subagent's run was not all written: {}.",
                report(&e)
            ));
        }
    }

    /// What the conversation's last turn waits for, when it waits.
    pub(crate) fn waiting(&self) -> Option<&Waiting> {
        self.session.waiting()
    }

    /// `event` was sent with `payload`: the turn that waits for it goes on
    /// (recorded first, so a restart before it does keeps it). A payload
    /// over [`MAX_PAYLOAD_BYTES`] of JSON is refused.
    pub(crate) async fn wake(&mut self, event: &str, payload: Value) -> Result<(), WakeError> {
        // Memory's wait is only a fast path: the session syncs with
        // the file (reloading when memory holds nothing) and
        // refuses a wrong event or an empty file there.
        if let Some(waiting) = self.session.waiting() {
            if waiting.woken {
                return Err(WakeError::Woken);
            }
            if !waiting.waits_for(event) {
                return Err(WakeError::OtherEvent {
                    event: event.to_string(),
                    waits_for: waiting.event.clone(),
                });
            }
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
        self.session.wake(woken).await.map_err(wake_failed)?;
        Ok(())
    }

    /// A fresh session from now on (/clear): nothing waits.
    pub(crate) fn switch(&mut self, hooks: &RuntimeHooks) {
        self.session.take_waiting();
        self.stopped_open = false;
        self.suspended = false;
        self.disarm();
        let file = hooks.store();
        let id = file.session_id().to_string();
        let path = file.path().to_path_buf();
        self.session.switch(path, file, &id);
    }

    /// One turn of main on `input`.
    ///
    /// A turn that waits, before its wait is over: a non-empty `input` ends
    /// the wait early and goes on with it as the next thing the model reads
    /// (steered in, each part on its own); an empty one runs nothing (the
    /// turn still waits). A turn whose wait is over, or that a resumed
    /// session stopped part way in, goes on first; then `input` runs as a
    /// turn of its own, or, when that turn waits again, ends its wait as
    /// above. It does not run, and the ending returned is the resumed
    /// turn's, when `input` is empty, when the resumed turn ended aborted,
    /// or when the human stopped it
    /// ([`AgentControl::interrupted`](haest_core::AgentControl::interrupted))
    /// whatever it ended on: one stopped as it ended keeps its own ending.
    /// A stop before `input` began, after the resumed turn or with none to
    /// go on with, keeps it from running too. However it did not run, a
    /// non-empty `input` comes back unread ([`TurnOutcome::input_unread`]):
    /// steered into a turn that went on and ended before reading it,
    /// stopped or not, it is taken off the control again.
    pub(crate) async fn turn(
        &mut self,
        agent: &mut Agent,
        input: &MainInput,
        jobs: Option<&JobHub>,
        sink: &mut dyn EventSink,
    ) -> TurnOutcome {
        let control = agent.control();
        let text = input.text();
        let unread = |mut end: TurnOutcome| {
            end.input_unread = !text.is_empty();
            end
        };
        let goes_on = if let Some(waiting) = self.session.waiting().cloned() {
            let due = waiting.due(now_ms());
            if !due && text.is_empty() {
                return TurnOutcome::new(StopReason::Waiting);
            }
            if !due {
                return self.ends_the_wait(agent, input, &waiting, jobs, sink).await;
            }
            self.session.take_waiting();
            self.disarm();
            Some(waiting.run)
        } else {
            self.session.take_unfinished()
        };
        if let Some(key) = goes_on {
            begin_turn(jobs, Some(&key));
            let run = agent.resume_durable(&key, sink).await;
            // Waiting again, it is told only once `input` does not end it.
            let resumed = self.ended(&key, run, &control, false).await;
            // It waits again: `input` ends that wait, as any wait not over.
            // Handed back to run next instead, a wait already due again
            // then would go on and wait again, each turn, for good.
            if resumed.stop_reason == StopReason::Waiting
                && !control.interrupted()
                && !text.is_empty()
                && let Some(waiting) = self.session.waiting().cloned()
            {
                return self.ends_the_wait(agent, input, &waiting, jobs, sink).await;
            }
            if resumed.stop_reason == StopReason::Waiting {
                self.says_it_waits();
            }
            let stops = matches!(
                resumed.stop_reason,
                StopReason::Aborted | StopReason::Waiting
            );
            if control.interrupted() || text.is_empty() || stops {
                return unread(resumed);
            }
        }
        // Stopped in the busy period before anything ran, `run_durable`
        // ends at once, journaling nothing, its input unread; the key it
        // was given is a gap the file's numbering steps over.
        let key = self.session.next_key();
        begin_turn(jobs, Some(&key));
        let run = agent.run_durable(&key, &text, sink).await;
        self.ended(&key, run, &control, true).await
    }

    /// `waiting`'s wait ended early by `input` (non-empty): its end
    /// recorded, `input` steered in, and the turn goes on with it as the
    /// next thing the model reads. A turn that ends before it reads it, for
    /// any reason (the human's stop, a failure, a cap), leaves it queued:
    /// it is taken off again and comes back unread.
    ///
    /// An end that cannot be recorded (the session file refuses the write,
    /// or does not show it read back) ends nothing: gone on, the turn would read only the records that
    /// landed, answer its Wait call "waiting" again and never read the
    /// input. The turn still waits, armed, and ends `Error`, saying why
    /// and what it waits for, with `input` unread. When the write
    /// reported failure and the file cannot be read to tell whether it
    /// landed, the end is unknown rather than unwritten; nothing ends
    /// either way.
    async fn ends_the_wait(
        &mut self,
        agent: &mut Agent,
        input: &MainInput,
        waiting: &Waiting,
        jobs: Option<&JobHub>,
        sink: &mut dyn EventSink,
    ) -> TurnOutcome {
        let control = agent.control();
        // An earlier wake already in the file ends the wait the same
        // way, and so does the file showing nothing waits any more:
        // `input` steers in and the turn goes on.
        match self.session.wake(Woken::Message).await {
            Ok(())
            | Err(haest_durable::Wake::AlreadyWoken)
            | Err(haest_durable::Wake::NotWaiting) => {}
            Err(error) => {
                let error = wake_failed(error);
                // One string for the human here and the turn's end, which is
                // all a peer sees of it.
                let why = match &error {
                    WakeError::Unknown => format!(
                        "The input did not run: the wait's end may or may not be recorded, and the session file cannot be read to tell, so the turn still waits: {}",
                        report(&error)
                    ),
                    _ => format!(
                        "The input did not run: the wait's end could not be written to the session file, so the turn still waits: {}",
                        report(&error)
                    ),
                };
                self.hooks.error(&why);
                self.says_it_waits();
                let mut end = TurnOutcome::error(StopReason::Error, why);
                end.input_unread = true;
                return end;
            }
        }
        self.session.take_waiting();
        self.disarm();
        let steered = input.steer(&control);
        begin_turn(jobs, Some(&waiting.run));
        let run = agent.resume_durable(&waiting.run, sink).await;
        let mut end = self.ended(&waiting.run, run, &control, true).await;
        // A turn takes what is queued at its next step, all of it as one
        // message: still queued, none of it was read.
        if steered.withdraw(&control) {
            end.input_unread = true;
        }
        end
    }

    /// The human told what the turn waits for, if it waits.
    fn says_it_waits(&self) {
        if let Some(waiting) = self.session.waiting() {
            let says = waiting.says(now_ms());
            self.hooks.info(&format!("Waiting {says}."));
        }
    }

    /// The run `key` ended so: as a turn's ending. One that waits is
    /// armed, and the human told what it waits for when `tell`.
    async fn ended(
        &mut self,
        key: &RunKey,
        run: Result<RunOutcome, RunError>,
        control: &AgentControl,
        tell: bool,
    ) -> TurnOutcome {
        let end = outcome(run, &self.hooks);
        self.stopped_open = match end.stop_reason {
            StopReason::Waiting => true,
            // Stopped by a host, or failed: the file says whether it ended.
            StopReason::Aborted | StopReason::Error => match self.session.store().load(key).await {
                Ok(run) => run.is_some_and(|run| run.end.is_none()),
                // Unknown: taken as open, so what a resume would go on with
                // (its jobs, its subagents) is let go of, never ended.
                Err(e) => {
                    self.hooks.warn(&format!(
                        "Whether the stopped turn ended cannot be read from the session file, so it is kept for a resume: {}",
                        report(&e)
                    ));
                    true
                }
            },
            _ => false,
        };
        // The human's stop is no suspend, even of a run kept open because
        // its end could not be read back.
        self.suspended =
            end.stop_reason == StopReason::Aborted && self.stopped_open && !control.interrupted();
        if end.stop_reason != StopReason::Waiting {
            return end;
        }
        match self.session.waits(key).await {
            Ok(Some(_)) => {
                if tell {
                    self.says_it_waits();
                }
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

    fn run_store(&self) -> RunStoreRef {
        RunStoreRef::new(self.session.store().clone())
    }
}

/// EXPERIMENTAL: the Code programs in the background `records` (a resumed
/// session's) hold that are not done with, when this conversation cannot
/// take them on: `setting` is off now. The model was told each one's
/// result would arrive, so the human is told it will not.
pub(crate) fn programs_left(hooks: &RuntimeHooks, records: &[ToolRecord], setting: &str) {
    for id in BackgroundCode::left(records) {
        hooks.warn(&format!(
            "Code program {id} of this session is not taken on, and its result will not arrive: `{setting}` is off now. A resume with it on takes it on."
        ));
    }
}

/// [`programs_left`] for a session resumed with durable turns off: its
/// records are read from the session file `hooks` writes, through `fs`. A
/// file that cannot be read says nothing here.
pub(crate) async fn programs_left_without_durable(
    hooks: &RuntimeHooks,
    fs: &haest_core::fs::FsRef,
) {
    let file = hooks.store();
    let path = file.path().to_path_buf();
    let store = haest_durable::SessionRunStore::new(fs.clone(), path, file);
    if let Ok(records) = store.tool_records().await {
        programs_left(hooks, &records, "durable");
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

/// A durable run's ending as a turn's; a run that could not start is said
/// to the human and ends as an error.
fn outcome(run: Result<RunOutcome, RunError>, hooks: &RuntimeHooks) -> TurnOutcome {
    match run {
        Ok(run) => run.to_turn_outcome(),
        Err(e) => {
            let why = report(&e);
            hooks.error(&format!("The turn did not run: {why}"));
            TurnOutcome::error(StopReason::Error, why)
        }
    }
}
