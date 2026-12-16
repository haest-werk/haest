//! The numbers of the session file's messages ([`Numbering`]): what each of
//! main's events names its message by, and what each message of a history
//! is numbered.

use std::collections::VecDeque;

use haest_core::{
    Message,
    session::{MessageNumbers, ReplayedSession, SessionRecord, SessionSink},
};

use super::{RuntimeHooks, held};

/// The numbers of the messages in the session file records go to now: each
/// message record carries its own (`n`), taken as it is queued, so the
/// number an event names is the one the file holds; a record that does not
/// land leaves a gap ([`rewind_point`](haest_core::session::rewind_point)).
#[derive(Default)]
pub(super) struct Numbering {
    /// The highest number taken: the next message takes this plus 1.
    count: u64,
    /// Main's messages written and their numbers, oldest first, until
    /// their events take them ([`RuntimeHooks::take_numbered`]): the loop
    /// can write several before it emits the first (the input of one step,
    /// each sender's its own message).
    written: VecDeque<(u64, Message)>,
    /// The session's messages still in force, by number.
    live: MessageNumbers,
}

impl RuntimeHooks {
    /// `message` into the session file as a record of its own, under the
    /// next number; `main`: it is main's, and that number waits for its
    /// event.
    pub(super) fn write_message(&self, t: u64, message: Message, main: bool) {
        // Held while the record is queued, so the numbers go into the file
        // in the order they were taken.
        let mut numbering = held(&self.0.numbering);
        numbering.count += 1;
        let n = numbering.count;
        numbering.live.push(n, &message);
        let record = SessionRecord::Message {
            t,
            n: Some(n),
            message,
        };
        self.store().append(&record);
        if main && let SessionRecord::Message { message, .. } = record {
            numbering.written.push_back((n, message));
        }
    }

    /// The session's own numbers, from its file (a resume, or the history
    /// a rewind left): this run's next message takes the one after its
    /// highest.
    pub(crate) fn numbered_from(&self, saved: &ReplayedSession) {
        let mut numbering = held(&self.0.numbering);
        numbering.count = numbering.count.max(saved.numbered);
        numbering.live = saved.numbers.clone();
    }

    /// `numbers` in force from now on (a rewind's cut, or what it undoes);
    /// the ones they replace come back. The next number stays the next.
    pub(crate) fn replace_numbers(&self, numbers: MessageNumbers) -> MessageNumbers {
        std::mem::replace(&mut held(&self.0.numbering).live, numbers)
    }

    /// The number each of `history`'s messages was written under; None for
    /// one never written as a message (a compaction's summary, a result
    /// made up for an interrupted call). What a session's `history` reply
    /// numbers its messages by (feature `session`).
    ///
    /// A message takes its number as its record is queued, and keeps it
    /// here whether or not the record lands: one whose write failed still
    /// has a number the file lacks, and a rewind to it is refused
    /// ([`RewindError::UnknownMessage`](haest_core::session::RewindError::UnknownMessage))
    /// until these numbers are next read from the file (a resume, or a
    /// rewind that is made). Nothing waits for a write to land first.
    #[cfg(any(test, feature = "session"))]
    pub(crate) fn numbers_of(&self, history: &[Message]) -> Vec<Option<u64>> {
        held(&self.0.numbering).live.of(history)
    }

    /// The number in the session file of the oldest message main wrote
    /// that `is_its` says is an event's, taken: the event names it
    /// ([`EventSink::emit_numbered`](haest_core::EventSink::emit_numbered)).
    /// The ones written before it were never emitted (a quiet nudge), and
    /// go; the ones after it wait for their events. None when no message
    /// waiting is the event's (an answer that was emitted, never written):
    /// all keep waiting.
    pub(crate) fn take_numbered(&self, is_its: impl Fn(&Message) -> bool) -> Option<u64> {
        let mut numbering = held(&self.0.numbering);
        let at = numbering.written.iter().position(|(_, m)| is_its(m))?;
        numbering.written.drain(..at);
        numbering.written.pop_front().map(|(n, _)| n)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use haest_core::Message;
    use haest_settings::Settings;

    use super::held;
    use crate::testkit::hooks;

    /// A quiet nudge is written and never emitted; then B twice. B's event
    /// takes B's first number and drops the nudge, B's next event the
    /// second, and nothing is left waiting.
    #[tokio::test]
    async fn each_event_takes_the_oldest_message_that_is_its_own() {
        let (hooks, _) = hooks(Settings::bare(PathBuf::from("/w"), PathBuf::from("/h")));
        for text in ["keep going", "b", "b"] {
            hooks.write_message(1, Message::user(text), true);
        }
        let is_b = |m: &Message| matches!(m, Message::User(u) if u.content == "b");
        assert_eq!(hooks.take_numbered(is_b), Some(2));
        assert_eq!(hooks.take_numbered(is_b), Some(3));
        assert_eq!(hooks.take_numbered(is_b), None);
        assert!(held(&hooks.0.numbering).written.is_empty());
    }
}
