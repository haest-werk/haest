//! The person's stop gives back the person's input no turn read (T57): the
//! person typed it, then stopped, so none of it starts. Each input's
//! callers read [`SessionError::Unread`]; the session keeps no copy, and
//! its sender puts its own back where it was typed. Another program's
//! input, and what arrived for the conversation, keep their path.
//!
//! What a stop gives back, by where the input is: waiting for a turn of
//! its own, or behind a change ([`give_back_waiting`]); still being
//! rewritten (`Steering::give_back`); steered into the turn and not read
//! (withdrawn from the control by its receipt: [`give_back_left`], and at
//! the turn's end, `settle`); the turn's own input, stopped in its rewrite
//! or never read by the conversation ([`TurnOutcome::input_unread`]: a
//! durable turn that went on with a resumed one first).
//!
//! [`TurnOutcome::input_unread`]: haest_core::TurnOutcome::input_unread

use std::collections::VecDeque;

use haest_core::{AgentControl, SteerId};
use haest_wire::{Origin, State};

use super::{Command, Driver, Leftover, Waiter};
use crate::{Driven, Input, SessionError};

/// A person's input steered into a turn and not read by its end, under its
/// receipt, and who waits for it.
pub(super) struct HumanSteer {
    pub(super) id: SteerId,
    pub(super) done: Option<Waiter>,
}

/// `waiter`, if any, reads that its input was given back.
pub(super) fn unread(waiter: Option<Waiter>) {
    if let Some(w) = waiter {
        let _ = w.send(Err(SessionError::Unread));
    }
}

/// The person's inputs that wait for a turn of their own (`queue`), or
/// behind a change (`deferred`), are given back; true when there was one.
/// Only for a stop read while a turn runs: then `deferred` holds what came
/// before it.
pub(super) fn give_back_waiting<D>(
    queue: &mut VecDeque<(Input, Vec<Waiter>)>,
    deferred: &mut VecDeque<Command<D>>,
) -> bool {
    let before = deferred.len();
    deferred.retain_mut(|cmd| match cmd {
        Command::Submit { input, done } if input.origin == Origin::Human => {
            unread(done.take());
            false
        }
        _ => true,
    });
    give_back_queued(queue) | (deferred.len() < before)
}

/// The person's inputs that wait for a turn of their own are given back;
/// true when there was one.
fn give_back_queued(queue: &mut VecDeque<(Input, Vec<Waiter>)>) -> bool {
    let before = queue.len();
    queue.retain_mut(|(input, waiters)| {
        let human = input.origin == Origin::Human;
        if human {
            waiters.drain(..).for_each(|w| unread(Some(w)));
        }
        !human
    });
    queue.len() < before
}

impl<D: Driven> Driver<D> {
    /// The person's stop while no turn runs: what waits of theirs is given
    /// back, what the last turn left of theirs included, and the stream
    /// says what waits now. `deferred` is not touched: between turns it
    /// holds only what was sent after the stop, which runs.
    pub(super) fn stop_between(&mut self) {
        let control = self.driven.control();
        let mut given = give_back_queued(&mut self.queue);
        if let Some(left) = &mut self.leftover {
            given |= give_back_left(&control, left);
        }
        if given {
            self.publish_status(State::Idle);
        }
    }
}

/// The person's inputs `left` holds that are still unread in `control` are
/// withdrawn and given back; true when there was one.
pub(super) fn give_back_left(control: &AgentControl, left: &mut Leftover) -> bool {
    let before = left.humans.len();
    left.humans.retain_mut(|h| {
        let withdrawn = control.withdraw(h.id);
        if withdrawn {
            unread(h.done.take());
        }
        !withdrawn
    });
    left.humans.len() < before
}
