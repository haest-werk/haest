//! Running turns: the session runs them (haest-session's driver over the
//! runtime). What reaches main's inbox while a turn runs is steered into it;
//! what is left runs as the next turn, through the gate
//! (`inbox.rs`); the session file is flushed after every turn. Here: Ctrl+C
//! (while a turn runs: `interrupts.rs`), print mode's wait for background
//! work, and the exit code.

mod interrupts;

use std::{io::IsTerminal, process::ExitCode, time::Duration};

use haest::{
    AgentControl, StopReason, TurnOutcome,
    code::BackgroundCode,
    runtime::RuntimeHooks,
    session::{Control, Input, SessionError, SessionHandle},
    tools::{JobHub, SubagentHub},
};
use tokio::signal::unix::{SignalKind, signal};
use tokio_util::sync::CancellationToken;

pub(crate) use self::interrupts::watch_interrupts;
use crate::term::Runtime;

/// The conversation, running: a session over the runtime.
pub(crate) type Session = SessionHandle<Runtime>;

/// What Ctrl+C reaches while the session owns the runtime: taken from it
/// before it starts.
pub(crate) struct Brakes {
    control: AgentControl,
    hooks: RuntimeHooks,
    jobs: Option<JobHub>,
    subagents: SubagentHub,
    /// Main's Code programs in the background (`code_background`).
    programs: Option<BackgroundCode>,
    /// No terminal on stdin: a SIGINT comes from a supervisor (a CI cancel,
    /// `timeout -s INT`, a parent over `--stdio`), not a person, and
    /// suspends a durable turn so a resume goes on with it
    /// ([`AgentControl::suspend`]). With a terminal it is the human's
    /// interrupt, which ends it.
    supervised: bool,
    /// Durable turns are on (the `durable` setting): the second Ctrl+C
    /// settles the subagents' runs too ([`interrupts::wind_down`]).
    durable: bool,
}

impl Brakes {
    pub(crate) fn of(rt: &Runtime, durable: bool) -> Self {
        Self {
            control: rt.agent().control(),
            hooks: rt.hooks().clone(),
            jobs: rt.jobs().cloned(),
            subagents: rt.subagents().clone(),
            programs: rt.background_code().cloned(),
            supervised: !std::io::stdin().is_terminal(),
            durable,
        }
    }

    /// Stop the running turn as a SIGINT does ([`Self::supervised`]): a
    /// supervisor's suspends it; the human's is `session`'s stop
    /// ([`Control::Interrupt`]), which also gives back what they sent that
    /// no turn read, the turn's own input included while a `prompt.submit`
    /// hook still has it.
    fn stop_turn(&self, session: &Session) {
        if self.supervised {
            self.control.suspend();
            return;
        }
        // Sent, not waited for: the second Ctrl+C is heard meanwhile.
        let session = session.clone();
        tokio::spawn(async move { session.control(Control::Interrupt).await });
    }

    /// `text` on the terminal, as a warning.
    pub(crate) fn warn(&self, text: &str) {
        self.hooks.warn(text);
    }

    /// Ctrl+C between turns in print mode: what the wait waits for stops,
    /// the Code programs in the background (unheard) and the subagents.
    fn stop_background(&self) {
        let programs = self.programs.as_ref().map_or(0, BackgroundCode::stop_all);
        if programs > 0 {
            self.hooks
                .warn("Stopping the subagents and the Code programs in the background.");
        } else {
            self.hooks.warn("Stopping the subagents.");
        }
        self.subagents.stop_all();
    }

    /// The second Ctrl+C, with durable turns on: a suspended turn's Code
    /// programs in the background are suspended, to run again at its
    /// resume; an ended turn's are done with (noted so, landing with the
    /// session writer's queue in [`interrupts::wind_down`]), so no resume runs one
    /// again. Without durable turns they go with the process.
    fn halt_programs(&self) {
        match &self.programs {
            Some(programs) if self.durable && self.supervised => {
                programs.suspend_all();
            }
            Some(programs) if self.durable => {
                programs.stop_all();
            }
            _ => {}
        }
    }
}

/// How long a slash command stopped by Ctrl+C has to wind down (a compaction
/// books the summary call it stopped) before it is dropped.
pub(crate) const STOP_GRACE: Duration = Duration::from_secs(2);

/// A slash command, unless Ctrl+C comes first: then None. `cancel` fires,
/// the command gets [`STOP_GRACE`] to end (what heeds it books what it spent:
/// `/compact`'s summary call), and is dropped after that wherever it waits
/// (a session job it waits for is withdrawn, so the session goes on: a mod's
/// command that never answers). Between turns nothing else acts on Ctrl+C
/// ([`watch_interrupts`] leaves it to the prompt).
pub(crate) async fn unless_interrupted<T>(
    cancel: &CancellationToken,
    work: impl Future<Output = T>,
) -> Option<T> {
    stop_on(ctrl_c(), cancel, STOP_GRACE, work).await
}

/// The next Ctrl+C, listened for from this call on, not from the first
/// poll as `tokio::signal::ctrl_c` does: a Ctrl+C sent while the work it
/// races takes its first steps is heard too. Err when there is no Ctrl+C
/// to be had: no listener, or its stream ended (never a Ctrl+C).
pub(crate) fn ctrl_c() -> impl Future<Output = std::io::Result<()>> {
    let interrupts = signal(SignalKind::interrupt());
    async move {
        interrupts?
            .recv()
            .await
            .ok_or_else(|| std::io::Error::other("the signal driver is gone"))
    }
}

/// [`unless_interrupted`] with its interrupt and grace given.
pub(crate) async fn stop_on<T>(
    interrupt: impl Future<Output = std::io::Result<()>>,
    cancel: &CancellationToken,
    grace: Duration,
    work: impl Future<Output = T>,
) -> Option<T> {
    tokio::pin!(work);
    tokio::select! {
        biased;
        out = &mut work => return Some(out),
        signal = interrupt => if signal.is_err() {
            // No Ctrl+C to be had: the work's end is the only way on.
            return Some(work.await);
        },
    }
    cancel.cancel();
    // What heeds the stop ends now and books what it spent; what does not
    // is dropped after the grace.
    let _ = tokio::time::timeout(grace, work).await;
    None
}

/// A turn the human started: the mods' `prompt.submit` may rewrite the text
/// first, then anything the gate held rides in ahead of it (the session's
/// way with a person's input). Its end, or why there is none: the session
/// is gone, the human stopped before a turn read it
/// ([`SessionError::Unread`]), or its second try also ended before reading
/// it ([`SessionError::Unreadable`]).
pub(crate) async fn human(session: &Session, text: String) -> Result<TurnOutcome, SessionError> {
    session.turn(Input::human(text)).await
}

/// Print mode, after the human's turn: what waits runs, and while a
/// background subagent still works, its answer is waited for and run too
/// (the session does both). Ctrl+C between turns stops the subagents and
/// the wait.
pub(crate) async fn settle(session: &Session, brakes: &Brakes) {
    let settled = session.settled();
    tokio::pin!(settled);
    // One listener for the whole wait: a Ctrl+C sent while the turn's own
    // was handled is heard in the next round.
    let Ok(mut interrupts) = signal(SignalKind::interrupt()) else {
        return settled.await;
    };
    loop {
        tokio::select! {
            _ = &mut settled => return,
            signal = interrupts.recv() => {
                if signal.is_none() {
                    return settled.await;
                }
                if brakes.control.running() {
                    // The interrupt watch stops the turn; the wait goes on.
                    continue;
                }
                brakes.stop_background();
                return;
            }
        }
    }
}

/// How a turn of the conversation's own ended, for the human: what print
/// mode's exit code says, and the status the terminal is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    /// The model answered.
    Answered,
    /// The human stopped it.
    Interrupted,
    /// A durable turn waits for a time or an event.
    Waits,
    /// Anything else: it failed, a cap stopped it, the model refused.
    Failed,
}

impl Ended {
    /// A turn that stopped for `stop_reason`, with an error or not.
    pub(crate) fn of(stop_reason: StopReason, error: bool) -> Self {
        match stop_reason {
            StopReason::Aborted => Self::Interrupted,
            StopReason::Waiting => Self::Waits,
            StopReason::EndTurn if !error => Self::Answered,
            _ => Self::Failed,
        }
    }
}

/// How a print-mode run exits: 0 answered, 130 interrupted, 75 (EX_TEMPFAIL:
/// run it again later) a durable turn that waits, 1 anything else.
pub(crate) fn exit_code(end: &TurnOutcome) -> ExitCode {
    match Ended::of(end.stop_reason, end.error.is_some()) {
        Ended::Interrupted => ExitCode::from(130),
        Ended::Waits => ExitCode::from(crate::waits::WAITING),
        Ended::Answered => ExitCode::SUCCESS,
        Ended::Failed => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests;
