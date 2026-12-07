//! What the ledger says of its caps: why no further model call may go out
//! ([`Ledger::exhausted`]), and its one line for the human
//! ([`Ledger::summary`]).

use super::{Ledger, state::spent};
use crate::{
    messages::dollars,
    plural::counted,
    remedy::Limit,
    threshold::{Mark, Reading},
};

const STAYS: &str = "Posting again will not reset it.";

impl Ledger {
    /// Why no further model call may go out in this conversation, or None.
    /// The text ends with the host's remedy, if it has one.
    pub fn exhausted(&self) -> Option<String> {
        self.exhausted_at().map(|(text, _)| text)
    }

    /// [`exhausted`](Self::exhausted), and the cap that is spent.
    pub(crate) fn exhausted_at(&self) -> Option<(String, Option<Limit>)> {
        // The remedies run once the ledger is unlocked: one may read it.
        let ([usd, tokens], remedies) = {
            let state = self.state();
            (state.readings(), state.remedies.clone())
        };
        let at_cap = |r: &Reading| Mark::share(1.0).reached(r);
        let (r, text) = if at_cap(&usd) {
            let (spent, cap) = (
                dollars(usd.value, usd.estimated),
                usd.cap.unwrap_or_default(),
            );
            let text =
                format!("This conversation has spent {spent}; its budget is ${cap}. {STAYS}");
            (usd, text)
        } else if at_cap(&tokens) {
            let (billed, cap) = (
                counted(tokens.value as u64, "token"),
                tokens.cap.unwrap_or_default() as u64,
            );
            let text = format!(
                "This conversation has billed {billed} on models that report no price; the cap for those is {cap}. {STAYS}"
            );
            (tokens, text)
        } else {
            return None;
        };
        Some((r.remedied(text, &remedies), r.limit))
    }

    /// One line for the human: what was spent of each cap, "(no cap)" for
    /// one that is off, and `≈` before USD that holds an estimate.
    pub fn summary(&self) -> String {
        let [usd, tokens] = self.readings();
        format!("Conversation budget: {}; {}.", spent(&usd), spent(&tokens))
    }
}
