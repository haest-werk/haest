//! Who hears what once a turn returned ([`settle`]): each input it was
//! handed or had steered into it is either read (its callers get the
//! turn's end), given back to the person who stopped first, or left for
//! the next turn, exactly once. The control's receipts say which
//! ([`AgentControl::is_queued`]): once the turn returned, a steer it no
//! longer holds was read.

use haest_core::{AgentControl, StopReason, TurnOutcome};

use super::{Leftover, Waiter, give_back::HumanSteer, steering::Steer};

/// How a turn ran: its outcome, and the input steered into it.
pub(super) struct Ran {
    pub(super) outcome: TurnOutcome,
    pub(super) steered: Vec<Steer>,
}

impl Ran {
    /// Stopped before it ran: no model call, nothing in history, its input
    /// unread.
    pub(super) fn stopped() -> Self {
        let mut outcome = TurnOutcome::new(StopReason::Aborted);
        outcome.input_unread = true;
        Self {
            outcome,
            steered: Vec::new(),
        }
    }
}

/// The turn's own input: what it was handed, whose, and who waits for it.
pub(super) struct Own {
    pub(super) text: Option<String>,
    pub(super) human: bool,
    pub(super) waiters: Vec<Waiter>,
}

/// Where a returned turn's callers go.
pub(super) struct Settled {
    /// Their input was read: they get the turn's end.
    pub(super) read: Vec<Waiter>,
    /// The person's, given back unread: the person stopped first.
    pub(super) given: Vec<Waiter>,
    /// Left for the next turn.
    pub(super) left: Leftover,
}

/// Who hears what of the turn `ran`, which the person `stopped` or not.
/// A person's input still queued goes back to them once they stopped (it
/// is withdrawn), else it is left to run next; another program's left
/// unread runs next whatever happened. The turn's own input, unread
/// ([`TurnOutcome::input_unread`]) after a stop: the person's goes back,
/// another program's is steered again, to run next.
pub(super) fn settle(ran: Ran, own: Own, stopped: bool, control: &AgentControl) -> Settled {
    let mut settled = Settled {
        read: Vec::new(),
        given: Vec::new(),
        left: Leftover {
            humans: Vec::new(),
            waiters: Vec::new(),
            outcome: ran.outcome.clone(),
        },
    };
    for steer in ran.steered {
        match steer {
            Steer { id, done, .. } if !control.is_queued(id) => settled.read.extend(done),
            Steer {
                id,
                human: true,
                done,
            } if stopped => {
                control.withdraw(id);
                settled.given.extend(done);
            }
            Steer {
                id,
                human: true,
                done,
            } => settled.left.humans.push(HumanSteer { id, done }),
            Steer { done, .. } => settled.left.waiters.extend(done),
        }
    }
    let Own {
        text,
        human,
        mut waiters,
    } = own;
    match (stopped && ran.outcome.input_unread, human) {
        (true, true) => settled.given.append(&mut waiters),
        (true, false) => {
            if let Some(text) = text {
                control.steer(text);
            }
            settled.left.waiters.append(&mut waiters);
        }
        (false, _) => settled.read.append(&mut waiters),
    }
    settled
}
