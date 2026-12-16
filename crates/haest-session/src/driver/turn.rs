//! One turn under the driver: its events to the hub, input that arrives
//! steered into it (unless the conversation does not steer input in,
//! `Driven::steers_input`, or a rewind, a clear or a new model waits for
//! the turn's end: then after the turn, or after that change), an
//! interrupt and a snapshot at once, every other request after it. Requests are read whenever it waits
//! on host code (the rewriter), so an interrupt or a close always reaches
//! it.

use std::{collections::VecDeque, sync::Arc};

use haest_core::AgentControl;
use haest_wire::{Origin, Outbound, Path, Snapshot, State};
use tokio::sync::Notify;

use super::{
    Command, Driver, Leftover, Next, NextInput, answer, fail,
    give_back::{give_back_left, give_back_waiting, unread},
    running,
    settle::{Own, Ran, Settled, settle},
    sink::TurnSink,
    snapshot,
    steering::{Steering, steer},
    waits,
};
use crate::{Control, Driven, RewritePromptRef, SessionError};

/// A change waits in `deferred` for the turn to end that input sent after
/// it must come after: a rewind would cut it, a clear would drop it, a new
/// model would never have read it. That input waits behind it, in order,
/// rather than be steered into the running turn. Any other change (the
/// effort, where compaction runs) leaves input steering in as ever: "stop,
/// do this instead" still reaches the model at the next step.
fn change_waits<D>(deferred: &VecDeque<Command<D>>) -> bool {
    (deferred.iter()).any(|cmd| {
        matches!(
            cmd,
            Command::Control {
                control: Control::Rewind { .. } | Control::Clear | Control::SetModelSpec(_),
                ..
            }
        )
    })
}

/// A person's input: once they stopped the turn, it waits for one of its own.
fn is_human<D>(cmd: &Command<D>) -> bool {
    matches!(cmd, Command::Submit { input, .. } if input.origin == Origin::Human)
}

/// Whether `cmd`, input sent while the turn runs, waits in `deferred` for a
/// turn of its own instead of joining this one: the conversation does not
/// steer input in (`steering`, [`Driven::steers_input`]), a change it must
/// come after waits ([`change_waits`]), or the person `stopped` the turn and
/// it is theirs.
fn waits_for_the_end<D>(
    cmd: &Command<D>,
    deferred: &VecDeque<Command<D>>,
    steering: &Steering,
    stopped: bool,
) -> bool {
    !steering.on() || change_waits(deferred) || stopped && is_human(cmd)
}

impl<D: Driven> Driver<D> {
    /// Run `next` as a turn; its waiters get its outcome, and what it
    /// carries counts as steered into it. The whole of it is one busy
    /// period on the control ([`AgentControl::busy`]): a stop anywhere in
    /// it stops every agent turn the conversation begins after it. If the
    /// person stopped it, what of theirs it did not read is given back
    /// ([`give_back`](super::give_back)); who hears what is [`settle`]'s.
    pub(super) async fn turn(&mut self, next: Next) {
        let Next {
            input,
            waiters,
            carried,
            again,
        } = next;
        self.stopped = false;
        self.publish_status(State::Running);
        let control = self.driven.control();
        let _busy = control.busy();
        let rewriter = self.driven.rewriter();
        let mut steering = Steering::new(self.driven.steers_input());
        let human = input.human();
        let input = match input {
            NextInput::Human(text) => match &rewriter {
                Some(rewriter) => (self.rewrite(rewriter, &text, &mut steering).await)
                    .map(NextInput::HumanRewritten),
                None => Some(NextInput::HumanRewritten(text)),
            },
            ready => Some(ready),
        };
        let mut ran = match &input {
            Some(input) => {
                self.run_turn(input, &control, rewriter, &mut steering)
                    .await
            }
            None => Ran::stopped(),
        };
        ran.steered.splice(0..0, carried);
        // The person stopped it: through the session, or on the control
        // itself (a host's own stop) within this busy period.
        let stopped = self.stopped || control.interrupted();
        let outcome = ran.outcome.clone();
        let own = Own {
            input,
            human,
            again,
            waiters,
        };
        let Settled {
            read,
            given,
            unreadable,
            mut left,
        } = settle(ran, own, stopped, &control);
        if stopped {
            steering.give_back();
        }
        self.status = self.driven.status();
        // Every frame of the turn is in the stream before anyone hears it
        // ended, so a peer's reply can follow them.
        self.publish_status(State::Idle);
        answer(read, &outcome);
        given.into_iter().for_each(|w| unread(Some(w)));
        fail(unreadable, || SessionError::Unreadable);
        self.drain(steering, &control, &mut left).await;
        if !left.steers.is_empty() {
            self.leftover = Some(left);
        }
    }

    /// The running snapshot as it stands now, steering being rewritten
    /// counted in: asked while the turn's own input is rewritten, before
    /// [`run_turn`](Self::run_turn) starts saying what waits.
    fn waiting_now(&self, steering: &Steering) -> Snapshot {
        let control = self.driven.control();
        let inside = self.inside.steering_now(&control, steering.len());
        snapshot(
            &self.status,
            State::Running,
            waits(&self.queue, &self.deferred, &inside),
            self.hub.last_seq(),
        )
    }

    /// Publish [`waiting_now`](Self::waiting_now): input that arrived
    /// while the turn's own input was rewritten is counted at once, as
    /// [`run_turn`](Self::run_turn) counts it once the turn runs.
    fn publish_waiting(&self, steering: &Steering) {
        let now = self.waiting_now(steering);
        self.hub.publish(Path::main(), Outbound::Status(now));
    }

    /// The turn's own input through the rewriter, while requests are read
    /// as during the turn: None when an interrupt or a close stopped it
    /// first, or every handle is gone. Input that arrives meanwhile waits
    /// for it; it is rewritten once the turn runs. An interrupt gives back
    /// the person's input that waits ([`give_back`](super::give_back)).
    async fn rewrite(
        &mut self,
        rewriter: &RewritePromptRef,
        text: &str,
        steering: &mut Steering,
    ) -> Option<String> {
        let mut rewrite = rewriter.rewrite_prompt(text);
        loop {
            tokio::select! {
                biased;
                text = &mut rewrite => return Some(text),
                cmd = self.rx.recv() => match cmd {
                    Some(cmd @ Command::Submit { .. })
                        if waits_for_the_end(&cmd, &self.deferred, steering, self.stopped) =>
                    {
                        self.deferred.push_back(cmd);
                        self.publish_waiting(steering);
                    }
                    Some(Command::Submit { input, done }) => {
                        steering.push(Some(rewriter.clone()), input, done);
                        self.publish_waiting(steering);
                    }
                    Some(Command::Control { control: Control::Interrupt, reply }) => {
                        self.stopped = true;
                        steering.give_back();
                        give_back_waiting(&mut self.queue, &mut self.deferred);
                        let _ = reply.send(Ok(()));
                        return None;
                    }
                    Some(Command::Control { control: Control::Wake { .. }, reply }) => {
                        let _ = reply.send(Err(SessionError::TurnRuns));
                    }
                    Some(Command::Snapshot(tx)) => {
                        let _ = tx.send(self.waiting_now(steering));
                    }
                    Some(cmd @ Command::Close(_)) => {
                        self.closing = true;
                        self.deferred.push_back(cmd);
                        return None;
                    }
                    Some(cmd) => self.deferred.push_back(cmd),
                    None => {
                        // Every handle is gone: nobody waits for this turn.
                        self.orphaned = true;
                        return None;
                    }
                },
            }
        }
    }

    /// The turn itself, on `input`: a person's through
    /// [`Driven::human_turn`], another program's through [`Driven::run`].
    /// Input that arrives meanwhile is steered into it, in order, once
    /// through `rewriter`; once the person stopped it, theirs waits for a
    /// turn of its own instead.
    async fn run_turn(
        &mut self,
        input: &NextInput,
        control: &AgentControl,
        rewriter: Option<RewritePromptRef>,
        steering: &mut Steering,
    ) -> Ran {
        let mut steered = Vec::new();
        let entered = Arc::new(Notify::new());
        let mut sink = TurnSink {
            hub: self.hub.clone(),
            entered: entered.clone(),
        };
        let run = match input {
            NextInput::Human(text) | NextInput::HumanRewritten(text) => {
                self.driven.human_turn(text, &mut sink)
            }
            NextInput::Ready(input) => self.driven.run(input.clone(), &mut sink),
        };
        tokio::pin!(run);
        // What waits as it is now: steering lands at the turn's next step.
        macro_rules! now {
            () => {{
                let inside = self.inside.steering_now(control, steering.len());
                running(
                    &self.status,
                    waits(&self.queue, &self.deferred, &inside),
                    &self.hub,
                )
            }};
        }
        // How many waited, as the last status this turn sent said; a new
        // status goes out when that changed.
        let mut said = now!().queued;
        macro_rules! say {
            () => {{
                let now = now!();
                if now.queued != said {
                    said = now.queued;
                    self.hub.publish(Path::main(), Outbound::Status(now));
                }
            }};
        }
        loop {
            tokio::select! {
                // The turn first: it marks itself running on its first
                // poll, so an interrupt that comes right after reaches it.
                biased;
                outcome = &mut run => return Ran { outcome, steered },
                // A user message entered the conversation: steering that
                // did no longer waits (the turn's own prompt changes nothing).
                () = entered.notified() => say!(),
                Some((input, done)) = steering.next(), if !steering.is_empty() => {
                    steered.push(steer::<D>(control, input, done));
                    // Its text waits in the control now (Snapshot::waiting):
                    // the count did not change, so say!() would not send it.
                    let now = now!();
                    said = now.queued;
                    self.hub.publish(Path::main(), Outbound::Status(now));
                }
                cmd = self.rx.recv(), if !self.orphaned => match cmd {
                    Some(cmd @ Command::Submit { .. }) => {
                        if waits_for_the_end(&cmd, &self.deferred, steering, self.stopped) {
                            self.deferred.push_back(cmd);
                        } else if let Command::Submit { input, done } = cmd {
                            steering.push(rewriter.clone(), input, done);
                        }
                        // One more waits, for this turn's next step or its end.
                        say!();
                    }
                    Some(Command::Control { control: Control::Interrupt, reply }) => {
                        control.abort();
                        self.stopped = true;
                        let given = steering.give_back();
                        if give_back_waiting(&mut self.queue, &mut self.deferred) || given {
                            // What waits, as the person's stop left it.
                            say!();
                        }
                        let _ = reply.send(Ok(()));
                    }
                    Some(Command::Control { control: Control::Wake { .. }, reply }) => {
                        let _ = reply.send(Err(SessionError::TurnRuns));
                    }
                    Some(Command::Snapshot(tx)) => {
                        let _ = tx.send(now!());
                    }
                    Some(cmd @ Command::Close(_)) => {
                        // The session closes, not the human interrupting:
                        // a durable turn stays one a resume goes on with.
                        control.suspend();
                        self.closing = true;
                        self.deferred.push_back(cmd);
                    }
                    Some(cmd) => self.deferred.push_back(cmd),
                    None => {
                        // Every handle is gone: nobody watches this turn.
                        // Stopped as a close stops it, to go on later.
                        self.orphaned = true;
                        control.suspend();
                    }
                },
            }
        }
    }

    /// Input still being rewritten when the turn ended goes in as it comes:
    /// it was not read, so it runs next. Requests are read meanwhile, as
    /// between turns: a snapshot is answered, an interrupt gives back the
    /// person's input that has not run (what is still being rewritten
    /// included: its rewrite is dropped) while another program's goes on
    /// in, to run next; a close or every handle gone drops it (its callers
    /// read Closed), the rest wait.
    async fn drain(&mut self, mut steering: Steering, control: &AgentControl, left: &mut Leftover) {
        while !steering.is_empty() && !self.closing && !self.orphaned {
            tokio::select! {
                biased;
                Some((input, done)) = steering.next() => {
                    left.steers.push(steer::<D>(control, input, done));
                }
                cmd = self.rx.recv() => match cmd {
                    Some(Command::Control { control: Control::Interrupt, reply }) => {
                        steering.give_back();
                        give_back_left(control, left);
                        give_back_waiting(&mut self.queue, &mut self.deferred);
                        self.publish_status(State::Idle);
                        let _ = reply.send(Ok(()));
                    }
                    Some(Command::Snapshot(tx)) => {
                        let _ = tx.send(self.snapshot(State::Idle));
                    }
                    Some(cmd) => {
                        self.closing |= matches!(cmd, Command::Close(_));
                        self.deferred.push_back(cmd);
                    }
                    None => self.orphaned = true,
                },
            }
        }
    }
}
