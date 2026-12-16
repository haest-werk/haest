//! Who hears what once a turn returned ([`settle`]): each input it was
//! handed or had steered into it is either read (its callers get the
//! turn's end), given back to the person who stopped first, or left for
//! the next turn, exactly once. The control's receipts say which
//! ([`AgentControl::is_queued`]): once the turn returned, a steer it no
//! longer holds was read.

use haest_core::{AgentControl, InputPart, StopReason, TurnOutcome};

use super::{Leftover, NextInput, Waiter, fail, steering::Steer};
use crate::SessionError;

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

/// The turn's own input: what it was handed (never a text still to
/// rewrite), whose, and who waits for it.
pub(super) struct Own {
    pub(super) input: Option<NextInput>,
    pub(super) human: bool,
    /// It runs again, left unread by the turn before with no stop.
    pub(super) again: bool,
    pub(super) waiters: Vec<Waiter>,
}

/// Where a returned turn's callers go.
pub(super) struct Settled {
    /// Their input was read: they get the turn's end.
    pub(super) read: Vec<Waiter>,
    /// The person's, given back unread: the person stopped first.
    pub(super) given: Vec<Waiter>,
    /// The person's, given back unread: its second try also ended before
    /// reading it, with no stop.
    pub(super) unreadable: Vec<Waiter>,
    /// Left for the next turn.
    pub(super) left: Leftover,
}

/// Who hears what of the turn `ran`, which the person `stopped` or not.
/// A person's input still queued goes back to them once they stopped (it
/// is withdrawn), else it is left to run next; another program's left
/// unread runs next whatever happened. The turn's own input, unread
/// ([`TurnOutcome::input_unread`]): after a stop the person's goes back;
/// otherwise (another program's, or nobody stopped it: a durable turn that
/// went on with a resumed one that failed before reading it) it is steered
/// again, to run next, the person's as theirs, another program's as it is
/// (it passed the gate), each of its parts on its own, who waits for it on
/// the first; once only: one that runs `again` and is left
/// unread once more (the turn cannot read it: a wait whose end cannot be
/// written) goes back to the person unread (as unreadable, not stopped),
/// and another program's callers
/// hear the turn's end, which says it went unread, unless the person
/// stopped that run: then it is steered again as after any stop (it only
/// repeats while the person keeps stopping it). Each try is a turn of its
/// own and says why it ended: a wait whose end cannot be written is
/// reported by both tries (to the person, and on each turn's end). Unread
/// with no text, a close or every handle gone stopped its rewrite: its
/// callers read Closed.
pub(super) fn settle(ran: Ran, own: Own, stopped: bool, control: &AgentControl) -> Settled {
    let mut settled = Settled {
        read: Vec::new(),
        given: Vec::new(),
        unreadable: Vec::new(),
        left: Leftover {
            steers: Vec::new(),
            outcome: ran.outcome.clone(),
        },
    };
    for steer in ran.steered {
        if steer.human && stopped {
            match control.withdraw(steer.id) {
                Some(_) => settled.given.extend(steer.done),
                None => settled.read.extend(steer.done),
            }
        } else if control.is_queued(steer.id) {
            settled.left.steers.push(steer);
        } else {
            settled.read.extend(steer.done);
        }
    }
    let Own {
        input,
        human,
        again,
        mut waiters,
    } = own;
    match (ran.outcome.input_unread, input) {
        (true, _) if stopped && human => settled.given.append(&mut waiters),
        (true, Some(_)) if again && human => settled.unreadable.append(&mut waiters),
        (true, Some(_)) if again && !stopped => settled.read.append(&mut waiters),
        (true, Some(input)) => {
            let parts = match input {
                NextInput::Ready(input) => input.into_iter().collect(),
                NextInput::Human(text) | NextInput::HumanRewritten(text) => {
                    vec![InputPart::Message(text)]
                }
            };
            for part in parts {
                settled.left.steers.push(Steer {
                    id: control.steer(part),
                    human,
                    again: true,
                    done: std::mem::take(&mut waiters),
                });
            }
            // An input of no part had nothing to read.
            settled.read.append(&mut waiters);
        }
        (true, None) => fail(waiters, || SessionError::Closed),
        (false, _) => settled.read.append(&mut waiters),
    }
    settled
}
