//! One turn of main's input ([`MainInput`]): the caller's own text, and
//! what rides in with it.

use haest_core::{AgentControl, SteerId, TurnOutcome};

/// One turn of main's input, in the order the model reads it: the caller's
/// own text (the human's, or the input a host handed in), and what rides in
/// with it (what the gate held for the human's next turn). A turn that
/// never reads it says so ([`TurnOutcome::input_unread`](haest_core::TurnOutcome::input_unread)):
/// the caller's own text is the caller's again, and what rode in with it is
/// put back on the control ([`ended`](Self::ended)), to run next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MainInput {
    parts: Vec<String>,
    /// Which part is the caller's own.
    own: usize,
}

impl MainInput {
    /// The caller's `text`, nothing riding in with it.
    pub(crate) fn own(text: impl Into<String>) -> Self {
        Self {
            parts: vec![text.into()],
            own: 0,
        }
    }

    /// The caller's `text` after what rides in ahead of it.
    pub(crate) fn after(ahead: String, text: impl Into<String>) -> Self {
        Self {
            parts: vec![ahead, text.into()],
            own: 1,
        }
    }

    /// The caller's `text`, then what rides in after it.
    pub(crate) fn before(text: impl Into<String>, after: impl IntoIterator<Item = String>) -> Self {
        let mut parts = vec![text.into()];
        parts.extend(after);
        Self { parts, own: 0 }
    }

    /// The whole of it as one text, its parts joined by blank lines.
    pub(crate) fn text(&self) -> String {
        self.parts.join("\n\n")
    }

    /// Each non-empty part steered into `control` (a turn that waits reads
    /// it as its next input): the receipt of the caller's own, if it had
    /// any text. Unread, the rest stays queued.
    pub(crate) fn steer(&self, control: &AgentControl) -> Option<SteerId> {
        let mut own = None;
        for (at, part) in self.parts.iter().enumerate() {
            if part.is_empty() {
                continue;
            }
            let id = control.steer(part.as_str());
            if at == self.own {
                own = Some(id);
            }
        }
        own
    }

    /// `end` of a turn run on this input as a whole text: when the turn
    /// never read it ([`TurnOutcome::input_unread`]), what rode in with the
    /// caller's text goes back on `control`, each part on its own, to run
    /// next. (Input [`steer`](Self::steer)ed in stays queued instead.)
    pub(crate) fn ended(&self, end: TurnOutcome, control: &AgentControl) -> TurnOutcome {
        if end.input_unread {
            let riders =
                (self.parts.iter().enumerate()).filter(|(at, p)| *at != self.own && !p.is_empty());
            for (_, part) in riders {
                control.steer(part.as_str());
            }
        }
        end
    }
}
