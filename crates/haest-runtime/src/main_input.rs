//! One turn of main's input ([`MainInput`]): the caller's own text, and
//! what rides in with it.

#[cfg(feature = "durable")]
use haest_core::{AgentControl, SteerId};
use haest_tools::Held;

/// One turn of main's input, in the order the model reads it: the caller's
/// own text (the human's, or the input a host handed in), and what rides in
/// with it (what the gate held for the human's next turn, under its label).
/// A turn that never reads it says so ([`TurnOutcome::input_unread`](haest_core::TurnOutcome::input_unread)):
/// the caller's own text is the caller's again, and what the gate held is
/// the gate's again as it was ([`held`](Self::held)), never a turn of its
/// own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MainInput {
    parts: Vec<String>,
    /// What the gate held, as it took it: what rides in with the caller's
    /// text, labeled, is made from it.
    held: Held,
}

impl MainInput {
    /// The caller's `text`, nothing riding in with it.
    pub(crate) fn own(text: impl Into<String>) -> Self {
        Self {
            parts: vec![text.into()],
            held: Held::default(),
        }
    }

    /// The human's `text` with what the gate `held` for it: ahead of it,
    /// or after it when the host passes the text on as it is (`framed`).
    pub(crate) fn human(text: impl Into<String>, held: Held, framed: bool) -> Self {
        let text = text.into();
        let parts = match (framed, held.ahead_of_human(), held.after_human()) {
            (false, Some(ahead), _) => vec![ahead, text],
            (true, _, Some(after)) => vec![text, after],
            _ => vec![text],
        };
        Self { parts, held }
    }

    /// The whole of it as one text, its parts joined by blank lines.
    pub(crate) fn text(&self) -> String {
        self.parts.join("\n\n")
    }

    /// What the gate held for it, to give back when no turn read it.
    pub(crate) fn held(self) -> Held {
        self.held
    }

    /// Each non-empty part steered into `control` (a turn that waits reads
    /// it as its next input): their receipts.
    #[cfg(feature = "durable")]
    pub(crate) fn steer(&self, control: &AgentControl) -> Steered {
        let parts = self.parts.iter().filter(|p| !p.is_empty());
        Steered(parts.map(|p| control.steer(p.as_str())).collect())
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
