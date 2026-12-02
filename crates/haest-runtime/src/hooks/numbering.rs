//! The numbers of the session file's messages ([`Numbering`]): what each of
//! main's events names its message by.

use haest_core::Message;

use super::{RuntimeHooks, held};

/// The numbers of the messages in the session file records go to now: a
/// message's place among its `message` records, 1 first
/// ([`rewind_point`](haest_core::session::rewind_point)).
#[derive(Default)]
pub(super) struct Numbering {
    /// How many message records the file holds: the number of the last.
    count: u64,
    /// Main's last message and its number, until its event takes it
    /// ([`RuntimeHooks::take_numbered`]).
    last: Option<(u64, Message)>,
}

impl Numbering {
    /// A message record was queued: it takes the next number.
    pub(super) fn count_one(&mut self) {
        self.count += 1;
    }

    /// Main's `message` was queued: it takes the next number, which waits
    /// for the message's event.
    pub(super) fn main(&mut self, message: Message) {
        self.count_one();
        self.last = Some((self.count, message));
    }
}

impl RuntimeHooks {
    /// The session file held `count` messages before this run wrote one
    /// (a resume, [`ReplayedSession::numbered`](haest_core::session::ReplayedSession::numbered)):
    /// they come first, so this run's messages are numbered after them.
    pub(crate) fn numbered_before(&self, count: u64) {
        held(&self.0.numbering).count += count;
    }

    /// Main's last message and its number in the session file, taken: its
    /// event names it ([`EventSink::emit_numbered`](haest_core::EventSink::emit_numbered)).
    /// None once taken, until main writes another.
    pub(crate) fn take_numbered(&self) -> Option<(u64, Message)> {
        held(&self.0.numbering).last.take()
    }
}
