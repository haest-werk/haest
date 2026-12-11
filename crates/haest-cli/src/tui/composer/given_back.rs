//! What comes back into the composer, never sent: lines typed while a
//! turn ran, and texts the conversation gave back unread, in front of what
//! the human writes now (T57).

use haest::wire::GivenBack;
use rustyline::history::{History, SearchDirection};

use super::Composer;

impl Composer {
    /// `text` the human typed earlier and that never went out (lines typed
    /// while a turn ran): in front of what they write now (not of an older
    /// line Up shows), a blank line between, the caret where they are
    /// typing. Nothing is sent.
    pub(in crate::tui) fn put_back(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.back_to_the_draft();
        let front = if self.text.is_empty() {
            text.to_owned()
        } else {
            format!("{text}{}", GivenBack::BETWEEN)
        };
        self.insert_at(0, &front);
    }

    /// `text`, sent as the `sent`th turn and given back unread: in front of
    /// what the human writes now, among the texts given back before it in
    /// the order they were sent ([`GivenBack`]), the caret where they are
    /// typing. Nothing is sent.
    pub(in crate::tui) fn give_back(&mut self, sent: u64, text: &str) {
        self.back_to_the_draft();
        let (at, put) = self.given_back.place(&self.text, sent, text);
        self.insert_at(at, &put);
    }

    /// While Up shows an older line, back to the text being written, so
    /// what comes back goes in front of it: the draft again, the caret at
    /// its end; or, once the human edited the older line, the draft, then
    /// that edit (a blank line between), the caret where it was in the
    /// edit. The draft stays first: it may begin with texts given back
    /// before, which the next one given back goes after
    /// ([`GivenBack`]).
    fn back_to_the_draft(&mut self) {
        let Some(i) = self.browsing.take() else {
            return;
        };
        let draft = std::mem::take(&mut self.draft);
        let shown = self.history.get(i, SearchDirection::Forward);
        if matches!(shown, Ok(Some(entry)) if entry.entry == self.text) {
            self.text = draft;
            self.caret = self.text.len();
        } else if !draft.is_empty() {
            let front = format!("{draft}{}", GivenBack::BETWEEN);
            self.insert_at(0, &front);
        }
    }

    /// `put` into the text at byte `at`, the caret moved on with what it
    /// stood after.
    fn insert_at(&mut self, at: usize, put: &str) {
        self.text.insert_str(at, put);
        if self.caret >= at {
            self.caret += put.len();
        }
    }
}
