//! Which message of a history has which number in its session
//! ([`MessageNumbers`]).

use crate::{messages::Message, stable_hash::hash64};

/// The messages of a session still in force, each by its number there (1
/// first, [`rewind_point`](super::rewind_point)) and a fingerprint of what
/// it says: what tells, for a history built from them (a replay's, or a
/// live agent's), which of its messages has which number ([`of`](Self::of)).
///
/// A history holds a session's messages in order, less the ones a
/// compaction summarised, plus messages no record holds: a compaction's
/// summary, the result made up for a tool call that never got one. Those
/// have no number.
///
/// ```
/// use haest_core::{Message, session::MessageNumbers};
///
/// let mut numbers = MessageNumbers::default();
/// numbers.push(1, &Message::user("hi"));
/// numbers.push(2, &Message::user("again"));
/// let history = [Message::user("summary"), Message::user("again")];
/// assert_eq!(numbers.of(&history), [None, Some(2)]);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageNumbers {
    /// Each message's number and fingerprint, in session order.
    held: Vec<(u64, u64)>,
}

impl MessageNumbers {
    /// `message`, numbered `number`, after the ones held.
    pub fn push(&mut self, number: u64, message: &Message) {
        self.held.push((number, fingerprint(message)));
    }

    /// How many messages are held.
    pub fn len(&self) -> usize {
        self.held.len()
    }

    /// No message is held.
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// The number of each of `history`'s messages, in its order; None for
    /// one that matches no message held here. Matched from the newest back,
    /// each to the newest held message that says the same and is older than
    /// the one the message after it matched: a history ends with its
    /// session's newest messages, and an older message that reads the same
    /// (a second "ok") never takes a newer one's number.
    pub fn of(&self, history: &[Message]) -> Vec<Option<u64>> {
        let mut numbers = vec![None; history.len()];
        let mut older = self.held.as_slice();
        for (i, message) in history.iter().enumerate().rev() {
            let print = fingerprint(message);
            if let Some(at) = older.iter().rposition(|(_, p)| *p == print) {
                numbers[i] = Some(older[at].0);
                older = &older[..at];
            }
        }
        numbers
    }
}

/// What `message` says, as one number: two messages that serialize alike
/// share it.
fn fingerprint(message: &Message) -> u64 {
    let json = serde_json::to_vec(message).expect("a message always serializes");
    hash64(&[&json])
}
