//! The hub's post office: whose card a message to main goes on, and a
//! background answer on its way back.

use super::SubagentHub;
use crate::agents::{MAIN_AGENT, Sender, members::Status};

impl SubagentHub {
    /// Whose card a message to main goes on: its sender's, or main's.
    pub(super) fn id_of(&self, sender: &Sender) -> String {
        let Sender::Agent(name) = sender else {
            return MAIN_AGENT.to_string();
        };
        let mut members = self.lock_members();
        members
            .get_mut(name)
            .map_or_else(|| MAIN_AGENT.to_string(), |m| m.id.clone())
    }

    /// Background agent `from`'s answer goes to whoever started it
    /// (`parent`) -- or to main
    /// ([`Inbox::submit_answer`](crate::Inbox::submit_answer)) when main
    /// started it or its starter has finished meanwhile. One for a starter a
    /// resume brings back, not back yet, waits for it. Never fails: an
    /// answer must not be lost to a race.
    pub(super) fn hand_back(&self, from: &str, parent: &str, text: String) {
        let mut members = self.lock_members();
        members.answered(from, &text);
        if let Some(p) = members
            .get_mut(parent)
            .filter(|p| p.status == Status::Running)
        {
            p.steer(text);
        } else if members.awaits(parent) {
            members.hold(parent, text);
        } else {
            drop(members);
            self.0.parent.submit_answer(text);
        }
    }
}
