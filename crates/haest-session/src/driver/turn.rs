//! One turn under the driver: its events to the hub, input that arrives
//! steered into it (unless a rewind, a clear or a new model waits for the
//! turn's end: then after that change), an interrupt and a snapshot at
//! once, every other request after it. Requests are read whenever it waits
//! on host code (the rewriter), so an interrupt or a close always reaches
//! it.

use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use haest_core::{AgentControl, StopReason, TurnOutcome};
use haest_wire::{Origin, Outbound, Path, State};

use super::{
    Command, Driver, Leftover, TurnInput, Waiter,
    give_back::{HumanSteer, give_back_left, give_back_waiting, unread},
    sink::TurnSink,
    snapshot,
    steering::{Steer, Steering, steer},
    waits,
};
use crate::{Control, Driven, RewritePromptRef, SessionError};

/// How a turn ran: its outcome, the input steered into it, and the user
/// messages it emitted.
struct Ran {
    outcome: TurnOutcome,
    steered: Vec<Steer>,
    users: usize,
}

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

impl<D: Driven> Driver<D> {
    /// Run `input` as a turn; `waiters` get its outcome. If the person
    /// stopped it, what of theirs it did not read is given back
    /// ([`give_back`](super::give_back)).
    pub(super) async fn turn(&mut self, input: TurnInput, mut waiters: Vec<Waiter>) {
        self.stopped = false;
        self.publish_status(State::Running);
        let control = self.driven.control();
        let rewriter = self.driven.rewriter();
        let mut steering = Steering::default();
        let human = matches!(input, TurnInput::Human(_) | TurnInput::HumanRewritten(_));
        let ready = match input {
            TurnInput::Human(text) => match &rewriter {
                Some(rewriter) => self.rewrite(rewriter, &text, &mut steering).await,
                None => Some(text),
            },
            TurnInput::HumanRewritten(text) | TurnInput::Ready(text) => Some(text),
        };
        let (ran, own) = match ready {
            Some(text) => {
                let ran = self
                    .run_turn(&text, human, &control, rewriter, &mut steering)
                    .await;
                (ran, Some(text))
            }
            // Stopped before it ran: no model call, nothing in history.
            None => {
                let outcome = TurnOutcome::new(StopReason::Aborted);
                let ran = Ran {
                    outcome,
                    steered: Vec::new(),
                    users: 0,
                };
                (ran, None)
            }
        };
        // The person stopped it: through the session, or on the control
        // itself (a host's own Ctrl+C), once a turn began.
        let stopped = self.stopped || (own.is_some() && control.interrupted());
        // The turn's own input is its first user message: a steer landed only
        // if one came after it and after the steer. (A steer that arrives
        // while queued input is being turned into a message counts as landed
        // early; it lands at the boundary after the next model call, unless
        // the turn is stopped first.) A person's that did not land and is
        // still queued on the control goes back, if they stopped.
        let mut left = Leftover {
            humans: Vec::new(),
            waiters: Vec::new(),
            outcome: ran.outcome.clone(),
        };
        let mut landed = Vec::new();
        let mut given = Vec::new();
        for steer in ran.steered {
            match steer.human {
                _ if ran.users > steer.at.max(1) => landed.extend(steer.done),
                Some(text) if stopped && control.withdraw(&text) => given.extend(steer.done),
                Some(text) => left.humans.push(HumanSteer {
                    text,
                    done: steer.done,
                }),
                None => left.waiters.extend(steer.done),
            }
        }
        // The turn's own, if the person's: given back when the stop came in
        // its rewrite, or the conversation put it back unread (a durable turn
        // that declined it). Who waits for a leftover the person's input ran
        // with reads the same.
        if human && stopped && own.as_ref().is_none_or(|text| control.withdraw(text)) {
            given.append(&mut waiters);
        }
        waiters.append(&mut landed);
        if stopped {
            steering.give_back();
        }
        self.status = self.driven.status();
        // Every frame of the turn is in the stream before anyone hears it
        // ended, so a peer's reply can follow them.
        self.publish_status(State::Idle);
        for waiter in waiters {
            let _ = waiter.send(Ok(ran.outcome.clone()));
        }
        given.into_iter().for_each(|w| unread(Some(w)));
        self.drain(steering, &control, &mut left).await;
        if !left.humans.is_empty() || !left.waiters.is_empty() {
            self.leftover = Some(left);
        }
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
                    Some(cmd @ Command::Submit { .. }) if change_waits(&self.deferred) => {
                        self.deferred.push_back(cmd);
                    }
                    Some(Command::Submit { input, done }) => {
                        steering.push(Some(rewriter.clone()), input, done);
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
                        let _ = tx.send(self.snapshot(State::Running));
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

    /// The turn itself, on `text`: a person's through
    /// [`Driven::human_turn`], another program's through [`Driven::run`].
    /// Input that arrives meanwhile is steered into it, in order, once
    /// through `rewriter`; once the person stopped it, theirs waits for a
    /// turn of its own instead.
    async fn run_turn(
        &mut self,
        text: &str,
        human: bool,
        control: &AgentControl,
        rewriter: Option<RewritePromptRef>,
        steering: &mut Steering,
    ) -> Ran {
        let users = Arc::new(AtomicUsize::new(0));
        let mut steered = Vec::new();
        let mut sink = TurnSink {
            hub: self.hub.clone(),
            users: users.clone(),
        };
        let run = if human {
            self.driven.human_turn(text, &mut sink)
        } else {
            self.driven.run(text, &mut sink)
        };
        tokio::pin!(run);
        loop {
            tokio::select! {
                // The turn first: it marks itself running on its first
                // poll, so an interrupt that comes right after reaches it.
                biased;
                outcome = &mut run => {
                    let users = users.load(Ordering::Relaxed);
                    return Ran { outcome, steered, users };
                }
                Some((input, done)) = steering.next(), if !steering.is_empty() => {
                    steered.push(steer(control, &users, input, done));
                }
                cmd = self.rx.recv(), if !self.orphaned => match cmd {
                    Some(cmd @ Command::Submit { .. })
                        if change_waits(&self.deferred) || self.stopped && is_human(&cmd) =>
                    {
                        self.deferred.push_back(cmd);
                    }
                    Some(Command::Submit { input, done }) => {
                        steering.push(rewriter.clone(), input, done);
                    }
                    Some(Command::Control { control: Control::Interrupt, reply }) => {
                        control.abort();
                        self.stopped = true;
                        let given = steering.give_back();
                        if give_back_waiting(&mut self.queue, &mut self.deferred) || given {
                            // What waits, as the person's stop left it.
                            let waits = waits(&self.queue, &self.deferred, self.inside);
                            let now = snapshot(&self.status, State::Running, waits, self.hub.last_seq());
                            self.hub.publish(Path::main(), Outbound::Status(now));
                        }
                        let _ = reply.send(Ok(()));
                    }
                    Some(Command::Control { control: Control::Wake { .. }, reply }) => {
                        let _ = reply.send(Err(SessionError::TurnRuns));
                    }
                    Some(Command::Snapshot(tx)) => {
                        let waits = waits(&self.queue, &self.deferred, self.inside);
                        let now = snapshot(&self.status, State::Running, waits, self.hub.last_seq());
                        let _ = tx.send(now);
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
    /// between turns: a snapshot is answered, an interrupt stops what is
    /// still being rewritten and gives back the person's input that has not
    /// run (another program's callers hear it ended aborted), a close or
    /// every handle gone drops it (its callers read Closed), the rest wait.
    async fn drain(&mut self, mut steering: Steering, control: &AgentControl, left: &mut Leftover) {
        while !steering.is_empty() && !self.closing && !self.orphaned {
            tokio::select! {
                biased;
                Some((input, done)) = steering.next() => {
                    match input.origin {
                        Origin::Human => {
                            let text = input.text.clone();
                            left.humans.push(HumanSteer { text, done });
                        }
                        Origin::Agent => left.waiters.extend(done),
                    }
                    control.steer(input.text);
                }
                cmd = self.rx.recv() => match cmd {
                    Some(Command::Control { control: Control::Interrupt, reply }) => {
                        steering.stop();
                        give_back_left(control, left);
                        give_back_waiting(&mut self.queue, &mut self.deferred);
                        self.publish_status(State::Idle);
                        let _ = reply.send(Ok(()));
                        return;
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
