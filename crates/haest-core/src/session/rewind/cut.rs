//! A rewind made on what a session file held, ready to write ([`Cut`]).

use super::{RewindError, rewind_point};
use crate::session::{ReplayedSession, SessionRecord, file::record_line, replay};

/// A rewind made on what a session file held, ready to write
/// ([`Cut::of`]): its record, the session the file replays to once that
/// record is in it, and whether it landed ([`Cut::landed_in`]). What the
/// conversation holds in memory is made from it, so memory and the file
/// agree without the file being read again.
#[derive(Debug)]
pub struct Cut {
    /// The number of the last message the cut keeps ([`rewind_point`]).
    pub to: u64,
    /// The `rewind` record to write.
    pub record: SessionRecord,
    /// What the file replays to with the record written after what it held.
    pub session: ReplayedSession,
    /// How many bytes the file held: the record lands after them.
    read: usize,
}

impl Cut {
    /// A rewind to message `number` of the session file that held `file`,
    /// its record stamped `t`.
    ///
    /// ```
    /// use haest_core::session::Cut;
    ///
    /// let file = [
    ///     r#"{"type":"message","t":1,"n":1,"message":{"role":"user","content":"hi"}}"#,
    ///     r#"{"type":"message","t":2,"n":2,"message":{"role":"user","content":"again"}}"#,
    /// ]
    /// .join("\n");
    /// let cut = Cut::of(file.as_bytes(), 1, 3)?;
    /// assert_eq!((cut.to, cut.session.messages.len()), (1, 1));
    /// // Nothing written yet: the record has not landed.
    /// assert!(!cut.landed_in(file.as_bytes()));
    /// # Ok::<(), haest_core::session::RewindError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RewindError::UnknownMessage`], as [`rewind_point`] refuses.
    pub fn of(file: &[u8], number: u64, t: u64) -> Result<Self, RewindError> {
        let text = String::from_utf8_lossy(file);
        let to = rewind_point(&text, number)?;
        let record = SessionRecord::Rewind { t, to };
        // A line of its own even after a torn last line, as the writer
        // starts it.
        let session = replay(&format!("{text}\n{}", record_line(&record)));
        Ok(Self {
            to,
            record,
            session,
            read: file.len(),
        })
    }

    /// Whether the record is a line of its own in `file`, the session file
    /// read again once it was written: it landed, whatever else failed.
    pub fn landed_in(&self, file: &[u8]) -> bool {
        let line = record_line(&self.record);
        let after = String::from_utf8_lossy(file.get(self.read..).unwrap_or_default());
        after.split('\n').any(|l| l == line.trim_end())
    }
}
