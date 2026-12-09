//! Ctrl+C while a turn runs: the first stops it, the second quits haest
//! once what the turn leaves behind has wound down.

use std::{
    sync::{Arc, PoisonError},
    time::Duration,
};

use haest::{
    AgentControl,
    runtime::{RuntimeHooks, kill_jobs, release_jobs},
    session::{Body, Frame, Subscription},
    tools::{JobHub, SubagentHub},
    wire::{Outbound, State},
};
use tokio::{
    signal::unix::{SignalKind, signal},
    task::JoinHandle,
};

use super::{Brakes, Session};
use crate::{
    render::{Exit, QUIT},
    term::TermUi,
};

/// How long the second Ctrl+C gives the cancelled turn to end on its own, and
/// then the session writer to land what it holds, before haest exits anyway.
const QUIT_GRACE: Duration = Duration::from_secs(1);

/// How often the second Ctrl+C looks whether the turn has ended.
const QUIT_POLL: Duration = Duration::from_millis(20);

/// The second Ctrl+C, before haest exits: the turn, cancelled at the first, gets
/// `grace` to end (`ended` resolves when it has), so a tool that heeds the stop
/// is answered and the answer queued; then the subagents are stopped, the
/// background jobs are killed and the session writer's queue lands, within
/// `grace` too. What does not make it in time is left (replay repairs a call
/// left unanswered): haest exits promptly.
///
/// `release`: the turn was suspended, not ended (a supervisor's SIGINT), so a
/// durable turn's jobs are let go instead, to run on for its resume
/// ([`release_jobs`]); the rest are killed all the same.
///
/// `subagents`, with durable turns on (none else: they go with the process,
/// as they always did): a suspended turn's are suspended
/// ([`SubagentHub::suspend_all`]), an ended turn's durable background ones
/// are done with ([`SubagentHub::end_all`]: noted so, landing with the
/// session writer's queue), so no resume takes one on again. None is waited
/// for.
pub(super) async fn wind_down(
    ended: impl Future<Output = ()>,
    hooks: &RuntimeHooks,
    (jobs, subagents): (Option<&JobHub>, Option<&SubagentHub>),
    release: bool,
    grace: Duration,
) {
    let _ = tokio::time::timeout(grace, ended).await;
    match subagents {
        Some(subagents) if release => {
            subagents.suspend_all();
        }
        Some(subagents) => {
            subagents.end_all();
        }
        None => {}
    }
    match jobs {
        Some(jobs) if release => {
            release_jobs(jobs).await;
        }
        Some(jobs) => {
            kill_jobs(jobs).await;
        }
        None => {}
    }
    let _ = tokio::time::timeout(grace, hooks.flush()).await;
}

/// Resolves once the turn `control` steers has ended.
async fn turn_ended(control: &AgentControl) {
    while control.running() {
        tokio::time::sleep(QUIT_POLL).await;
    }
}

/// Whether `frame` says a turn of the conversation's own has started
/// (Some(true)) or that none runs now (Some(false)); None when it says
/// neither. A `compacting` status is none: /compact is a slash command, and
/// its Ctrl+C is [`unless_interrupted`](super::unless_interrupted)'s.
fn turn_runs(frame: &Frame) -> Option<bool> {
    match &frame.body {
        Body::Wire(Outbound::Status(s)) if frame.path.is_main() => Some(s.state == State::Running),
        _ => None,
    }
}

/// Ctrl+C stops the running turn; a second Ctrl+C in the same turn quits
/// (a tool that ignores the stop must not hold the terminal hostage), after
/// [`wind_down`]. A turn runs from the session's say (`stream`'s status
/// `running`, which comes before a `prompt.submit` hook has the human's
/// line) or the agent's ([`AgentControl::running`]), and the stop is the
/// session's ([`Brakes::stop_turn`]): the human's input no turn read comes
/// back unread. Each Ctrl+C first has the terminal's reader deal with what
/// was typed ahead ([`Reader::interrupted`](crate::term::Reader::interrupted)),
/// and is the session's stop even between its turns, where that gives back
/// what the human sent and no turn took yet (the stream's `running` lags
/// the turn the session claimed). Between turns it does nothing more here:
/// the prompt reads its own Ctrl+C, a slash command has its own
/// ([`unless_interrupted`](super::unless_interrupted)), and print mode's
/// wait has its own ([`settle`](super::settle)). `stream` says when a new
/// turn starts; the watch ends with it. While a stop is asked, `term` says
/// a second Ctrl+C quits where it said what stops the turn
/// ([`stopping`](crate::render::Renderer::stopping)). Quitting leaves
/// `term` clean: no spinner on its last line.
///
/// The handler for SIGINT is in place when this returns, before the REPL's
/// first prompt: rustyline puts its own in place for each read and puts
/// back the one it found after it, so one installed during a read would be
/// undone (SIGINT would then end haest), and the line prompt's give-way,
/// which raises SIGINT inside the read (`prompt/line.rs`), would reach it.
#[expect(
    clippy::exit,
    reason = "a second Ctrl+C quits the CLI with the shell's 130"
)]
pub(crate) fn watch_interrupts(
    brakes: Arc<Brakes>,
    session: Session,
    mut stream: Subscription,
    ui: Arc<TermUi>,
) -> JoinHandle<()> {
    let ctrl_c = signal(SignalKind::interrupt());
    tokio::spawn(async move {
        let Ok(mut ctrl_c) = ctrl_c else {
            return;
        };
        let mut asked = false;
        // The session said a turn of its own runs.
        let mut runs = false;
        let term = &ui.term;
        let stopping = |asked| {
            let mut term = term.lock().unwrap_or_else(PoisonError::into_inner);
            term.stopping(asked);
        };
        loop {
            tokio::select! {
                frame = stream.recv() => match frame.map(|f| turn_runs(&f)) {
                    Some(Some(started)) => {
                        runs = started;
                        if asked && started {
                            asked = false;
                            stopping(false);
                        }
                    }
                    Some(None) => {}
                    None => return,
                },
                signal = ctrl_c.recv() => {
                    if signal.is_none() {
                        return;
                    }
                    // Before anything stops: the prompt the stop opens
                    // again never takes the terminal first.
                    if let Err(e) = ui.reader.interrupted() {
                        brakes.warn(&format!("What was typed meanwhile could not be kept: {e}"));
                    }
                    // The session's stop either way: between its turns it
                    // gives back what the human sent that waits (the stream's
                    // `running` can lag the turn it claimed), and stops
                    // nothing else. Only a turn running is told to the human,
                    // and only then does a second Ctrl+C quit.
                    ui.stopped_a_turn();
                    brakes.stop_turn(&session);
                    if !runs && !brakes.control.running() {
                        continue;
                    }
                    if asked {
                        brakes.halt_programs();
                        let ended = turn_ended(&brakes.control);
                        let agents = brakes.durable.then_some(&brakes.subagents);
                        let work = (brakes.jobs.as_ref(), agents);
                        wind_down(ended, &brakes.hooks, work, brakes.supervised, QUIT_GRACE).await;
                        // `exit` drops no call: a tool still running (a
                        // subagent's, a program's) and the MCP servers are
                        // ended here.
                        let _ = tokio::task::spawn_blocking(crate::signals::end_children).await;
                        // Held to the exit: nothing draws the spinner again,
                        // or tells the terminal anything after its last word.
                        let mut term = term.lock().unwrap_or_else(PoisonError::into_inner);
                        term.ended();
                        term.exit_status(Exit::Quit);
                        // The TUI's pane, if it is up, puts the answer cut
                        // off into the transcript and leaves the terminal
                        // as haest found it.
                        crate::tui::leave_now(term.pane_leave());
                        crate::modes::pastes_off();
                        // `exit` drops nothing: the terminal's modes are
                        // put back here (the line prompt's `NOFLSH`).
                        crate::modes::put_back_all();
                        std::process::exit(130);
                    }
                    asked = true;
                    stopping(true);
                    brakes.hooks.warn(&format!("Stopping the turn... ({QUIT})"));
                }
            }
        }
    })
}

#[cfg(test)]
mod tests;
