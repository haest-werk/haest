//! The numbers of the session file's messages ([`Numbering`]): what each of
//! main's events names its message by, and what each message of a history
//! is numbered.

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
    /// Main's last message and its number, until its event takes it
    /// ([`RuntimeHooks::take_numbered`]).
    last: Option<(u64, Message)>,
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
            numbering.last = Some((n, message));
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

    /// Main's last message and its number in the session file, taken: its
    /// event names it ([`EventSink::emit_numbered`](haest_core::EventSink::emit_numbered)).
    /// None once taken, until main writes another.
    pub(crate) fn take_numbered(&self) -> Option<(u64, Message)> {
        held(&self.0.numbering).last.take()
    }
}
