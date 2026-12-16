//! One turn of main's input ([`MainInput`]): the caller's own, and what
//! rides in with it.

use haest_core::TurnInput;
#[cfg(feature = "durable")]
use haest_core::{AgentControl, SteerId};
use haest_tools::Held;

use crate::inbox::says_whose;

/// One turn of main's input, in the order the model reads it, each part its
/// own user message: what the gate held for the human's next turn (under
/// haest's note that says what it is), then the caller's own (the human's
/// message, holding their text alone, or the input a host handed in). A
/// turn that never reads it says so
/// ([`TurnOutcome::input_unread`](haest_core::TurnOutcome::input_unread)):
/// the caller's own is the caller's again, and what the gate held is the
/// gate's again as it was ([`held`](Self::held)), never a turn of its own.
#[derive(Debug)]
pub(crate) struct MainInput {
    input: TurnInput,
    /// What the gate held, as it took it: what rides in ahead of the
    /// human's message is made from it.
    held: Held,
}

impl MainInput {
    /// The caller's `input`, nothing riding in with it.
    pub(crate) fn own(input: TurnInput) -> Self {
        Self {
            input,
            held: Held::default(),
        }
    }

    /// The human's `text` with what the gate `held` for it ahead of it,
    /// each held message that reads like an ANVIL answer opening with
    /// haest's line that it is not the human's ([`says_whose`]). The human's message
    /// holds `text` alone, ANVIL-framed or not: the frame says the human
    /// entered what is inside it (the spec's section 8.1).
    pub(crate) fn human(text: &str, held: Held) -> Self {
        Self {
            input: says_whose(held.to_input()).with_message(text),
            held,
        }
    }

    /// The whole of it, each part its own message.
    pub(crate) fn input(&self) -> &TurnInput {
        &self.input
    }

    /// The whole of it, consumed: for a caller that keeps no part of it.
    pub(crate) fn into_input(self) -> TurnInput {
        self.input
    }

    /// Nothing in it says anything: no part, or only empty ones.
    #[cfg(feature = "durable")]
    pub(crate) fn is_empty(&self) -> bool {
        self.input.parts().iter().all(|p| p.text().is_empty())
    }

    /// What the gate held for it, to give back when no turn read it.
    pub(crate) fn held(self) -> Held {
        self.held
    }

    /// Each non-empty part steered into `control`, each its own input (a
    /// turn that waits reads them as its next input): their receipts.
    #[cfg(feature = "durable")]
    pub(crate) fn steer(&self, control: &AgentControl) -> Steered {
        let parts = self.input.parts().iter().filter(|p| !p.text().is_empty());
        Steered(parts.map(|p| control.steer(p.clone())).collect())
    }
}

/// The receipts of a [`MainInput`] [`steer`](MainInput::steer)ed in.
#[cfg(feature = "durable")]
#[must_use = "input steered in and never read is withdrawn"]
pub(crate) struct Steered(Vec<SteerId>);

#[cfg(feature = "durable")]
impl Steered {
    /// Every part still queued in `control` taken off it: true when there
    /// was one. A turn takes all that is queued at once, so the parts are
    /// either all read or all still there.
    pub(crate) fn withdraw(&self, control: &AgentControl) -> bool {
        let mut unread = false;
        for &id in &self.0 {
            unread |= control.withdraw(id).is_some();
        }
        unread
    }
}
