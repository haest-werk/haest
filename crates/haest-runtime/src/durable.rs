//! EXPERIMENTAL: durable turns (feature `durable`, the `durable` setting).
//! Every turn of main runs with [`Agent::run_durable`] under its own key,
//! kept in the session file by haest-durable; a resumed session whose last
//! turn never ended goes on with it first ([`Agent::resume_durable`]).

use haest_core::{Agent, EventSink, StopReason, TurnOutcome, error::report, run::RunOutcome};
use haest_durable::DurableSession;

use crate::RuntimeHooks;

/// The conversation's durable turns over its session file.
#[derive(Debug)]
pub(crate) struct Durable {
    session: DurableSession,
}

impl Durable {
    /// Durable turns over the session file `hooks` writes now, or None (with
    /// a warning) when the file cannot be read: the turns then run as plain
    /// ones.
    pub(crate) async fn open(hooks: &RuntimeHooks, fs: &haest_core::fs::FsRef) -> Option<Self> {
        let file = hooks.store();
        let id = file.session_id().to_string();
        let path = file.path().to_path_buf();
        match DurableSession::open(fs.clone(), path, file, &id).await {
            Ok(session) => {
                if let Some(key) = session.unfinished() {
                    hooks.info(&format!(
                        "Turn {key} of this session stopped part way: it goes on where it stopped."
                    ));
                }
                Some(Self { session })
            }
            Err(e) => {
                hooks.warn(&format!(
                    "Durable turns are off: the session file cannot be read ({}).",
                    report(&e)
                ));
                None
            }
        }
    }

    /// The store the agent keeps its runs in.
    pub(crate) fn store(&self) -> haest_durable::SessionRunStore {
        self.session.store().clone()
    }

    /// Whether a turn waits to be gone on with: the last one of a resumed
    /// session, which never ended.
    pub(crate) fn has_unfinished(&self) -> bool {
        self.session.unfinished().is_some()
    }

    /// That turn's key.
    pub(crate) fn unfinished(&self) -> Option<&haest_core::run::RunKey> {
        self.session.unfinished()
    }

    /// A fresh session from now on (/clear).
    pub(crate) fn switch(&mut self, hooks: &RuntimeHooks) {
        let file = hooks.store();
        let id = file.session_id().to_string();
        let path = file.path().to_path_buf();
        self.session.switch(path, file, &id);
    }

    /// One turn of main on `input`: the turn that never ended first, when
    /// there is one, then `input` as a turn of its own (none when it is
    /// empty, or the resumed turn was interrupted).
    pub(crate) async fn turn(
        &mut self,
        agent: &mut Agent,
        hooks: &RuntimeHooks,
        input: &str,
        sink: &mut dyn EventSink,
    ) -> TurnOutcome {
        if let Some(key) = self.session.take_unfinished() {
            let resumed = outcome(agent.resume_durable(&key, sink).await, hooks);
            if input.is_empty() || resumed.stop_reason == StopReason::Aborted {
                return resumed;
            }
        }
        let key = self.session.next_key();
        outcome(agent.run_durable(&key, input, sink).await, hooks)
    }
}

/// One turn of main on `input`: through `durable` when the conversation's
/// turns are durable, else a plain [`Agent::run`].
pub(crate) async fn main_turn(
    agent: &mut Agent,
    durable: Option<&mut Durable>,
    hooks: &RuntimeHooks,
    input: &str,
    sink: &mut dyn EventSink,
) -> TurnOutcome {
    match durable {
        Some(durable) => durable.turn(agent, hooks, input, sink).await,
        None => agent.run(input, sink).await,
    }
}

/// A durable run's ending as a turn's; a run that could not start is said
/// to the human and ends as an error.
fn outcome(
    run: Result<RunOutcome, haest_core::run::RunError>,
    hooks: &RuntimeHooks,
) -> TurnOutcome {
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
