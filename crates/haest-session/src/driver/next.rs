//! What runs next ([`Driver::next_turn`]): what the last turn left unread
//! ([`Leftover`]) first, then a turn nobody asked for, then the queued
//! inputs in order.

use haest_core::{AgentControl, InputPart, TurnInput, TurnOutcome};
use haest_wire::Origin;

use super::{Driver, NextInput, Waiter, answer, fail, steering::Steer};
use crate::{Driven, SessionError};

/// Input steered into the last turn and not read by its end, each under
/// its receipt, in the order it went in: it runs next. The person's is
/// given back if the person stops before it runs.
pub(super) struct Leftover {
    pub(super) steers: Vec<Steer>,
    /// How the turn it was steered into ended: theirs, if its text is gone.
    pub(super) outcome: TurnOutcome,
}

/// The next turn: its input, who waits for it, and what the last turn
/// left that rides along unread on the control (see [`Driver::next_turn`]).
pub(super) struct Next {
    pub(super) input: NextInput,
    pub(super) waiters: Vec<Waiter>,
    pub(super) carried: Vec<Steer>,
    /// Its input runs again: a turn left it unread with no stop.
    pub(super) again: bool,
}

impl Next {
    fn new(input: NextInput, waiters: Vec<Waiter>) -> Self {
        Self {
            input,
            waiters,
            carried: Vec::new(),
            again: false,
        }
    }
}

impl<D: Driven> Driver<D> {
    /// The next turn to run, and who waits for it: what the last turn left
    /// unread ([`left_turn`](Self::left_turn)), then the next turn nobody
    /// asked for ([`Driven::next_agent_turn`]), then the queued inputs in
    /// order (a person's through `human_turn`, another program's through
    /// the gate).
    pub(super) fn next_turn(&mut self) -> Option<Next> {
        if let Some(left) = self.leftover.take()
            && let Some(next) = self.left_turn(left)
        {
            return Some(next);
        }
        if let Some(input) = self.driven.next_agent_turn() {
            return Some(Next::new(NextInput::Ready(input), Vec::new()));
        }
        while let Some((input, waiters)) = self.queue.pop_front() {
            match input.origin {
                Origin::Human => return Some(Next::new(NextInput::Human(input.text), waiters)),
                Origin::Agent => match self.driven.gate_agent(input.text.into()) {
                    Some(input) => return Some(Next::new(NextInput::Ready(input), waiters)),
                    None => fail(waiters, || SessionError::Held),
                },
            }
        }
        None
    }

    /// The turn what the last turn `left` runs as, if any.
    ///
    /// With a person's in it, it runs as the person's turn, on their texts
    /// alone (one message: they are all one sender's), taken off the
    /// control by receipt; the rest stays queued
    /// there, carried into that turn as steered into it, so a stop in it
    /// gives back only the person's. What is carried lands at the turn's
    /// first step, after the person's text, though it may have been sent
    /// before it. (What the gate held for the person rides in ahead of
    /// their text again: the turn that left it unread gave it back to the
    /// gate.) With none of theirs, a turn's own input that passed the gate
    /// runs the same way, as it is, each part its own message. With
    /// neither, what was left runs with
    /// what arrived since ([`Driven::take_unread`]), through the gate.
    fn left_turn(&mut self, left: Leftover) -> Option<Next> {
        let control = self.driven.control();
        let (humans, rest): (Vec<_>, Vec<_>) = left.steers.into_iter().partition(|s| s.human);
        if let Some((input, waiters, again)) = withdrawn(&control, humans, &left.outcome) {
            let texts: Vec<&str> = input.parts().iter().map(InputPart::text).collect();
            let input = NextInput::HumanRewritten(texts.join("\n\n"));
            let carried = rest;
            return Some(Next {
                input,
                waiters,
                carried,
                again,
            });
        }
        // Another program's own input its turn left unread passed the gate.
        let (ready, carried): (Vec<_>, Vec<_>) = rest.into_iter().partition(|s| s.again);
        if let Some((input, waiters, again)) = withdrawn(&control, ready, &left.outcome) {
            let input = NextInput::Ready(input);
            return Some(Next {
                input,
                waiters,
                carried,
                again,
            });
        }
        let waiters: Vec<Waiter> = carried.into_iter().flat_map(|s| s.done).collect();
        match self.driven.take_unread() {
            Some(input) => match self.driven.gate_agent(input) {
                Some(input) => return Some(Next::new(NextInput::Ready(input), waiters)),
                None => fail(waiters, || SessionError::Held),
            },
            None => answer(waiters, &left.outcome),
        }
        None
    }
}

/// `steers` taken off `control` by receipt: one input, each its own part,
/// who waits for them, and whether it runs `again` (every text that came
/// back does: one that has not had its second try yet gets it); None when
/// no text was still there. One a request between turns took went with
/// that turn: its callers hear `outcome`.
fn withdrawn(
    control: &AgentControl,
    steers: Vec<Steer>,
    outcome: &TurnOutcome,
) -> Option<(TurnInput, Vec<Waiter>, bool)> {
    let (mut input, mut waiters, mut again) = (TurnInput::new(), Vec::new(), true);
    for steer in steers {
        match control.withdraw(steer.id) {
            Some(part) => {
                input.extend([part]);
                waiters.extend(steer.done);
                again &= steer.again;
            }
            None => answer(steer.done, outcome),
        }
    }
    (!input.is_empty()).then_some((input, waiters, again))
}

#[cfg(test)]
mod tests;
