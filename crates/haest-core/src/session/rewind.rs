//! Cutting a session back to one of its messages: the records a `rewind`
//! leaves in force ([`live_lines`]), and the cut one may make
//! ([`rewind_point`]).
//!
//! A message's NUMBER names it in its session file: the `n` its record was
//! written with, else (a file from before haest wrote one) its place among
//! the file's `message` lines, 1 first. Every line counts, the ones a
//! rewind dropped and the ones this haest cannot read the body of too, so a
//! number names one message for the file's life: the file is append-only,
//! so the number is the same after a restart, and a message after a rewind
//! takes the next one, never a dropped one's. A record that did not land
//! leaves a gap in a numbered file, and shifts nothing after it.

use std::{io, path::PathBuf};

use serde_json::Value;

use super::{Line, ReplayedSession, SessionRecord, file::record_line, line_of, replay};
use crate::messages::Message;

/// Why a session was not cut back to a message.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RewindError {
    /// The session holds no message of this number to stop at: it never
    /// had one, an earlier rewind dropped it, or it is a tool change.
    #[error("the session has no message {number} to rewind to")]
    UnknownMessage {
        /// The number asked for.
        number: u64,
    },
    /// A durable turn is not over (it stopped part way, or it waits): a
    /// resume goes on with it, so nothing may be cut from under it. End it
    /// first (a turn of the human's), then rewind.
    #[error("a durable turn is not over; rewind once it has ended")]
    TurnOpen,
    /// The rewind names a session the conversation is no longer on (a
    /// /clear started a new one, numbered from 1 again): its number would
    /// name another message here, so nothing is cut.
    #[error("the conversation is on session {current} now, not {asked}")]
    OtherSession {
        /// The session the rewind named.
        asked: String,
        /// The session the conversation is on.
        current: String,
    },
    /// The session file could not be read.
    #[error("could not read the session file {}", path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// What reading it failed with.
        #[source]
        source: io::Error,
    },
    /// The rewind record did not land in the session file, so nothing was
    /// cut.
    #[error("could not write the rewind to the session file {}", path.display())]
    Write {
        /// The file.
        path: PathBuf,
        /// What writing it failed with.
        #[source]
        source: io::Error,
    },
    /// This conversation keeps no session file to cut.
    #[error("this conversation keeps no session to rewind")]
    NoSession,
}

/// A session file's lines still in force once its rewinds are applied, in
/// file order, and the highest message number it holds.
pub(crate) struct Live {
    /// Each line, with the highest message number written up to it (for a
    /// message, its own number). Blank and foreign lines are left out.
    pub(crate) lines: Vec<(u64, Line)>,
    /// The highest number of a message the file holds, the dropped ones
    /// too.
    pub(crate) numbered: u64,
}

/// `text`'s lines with what each `rewind` record dropped taken out: the
/// messages written before it whose number is past the one it names, and
/// the compactions written after that message (what they summarised is
/// gone with it). Everything else stays, the `rewind` records among it.
/// A rewind to a number the file never had drops nothing.
pub(crate) fn live_lines(text: &str) -> Live {
    let mut lines: Vec<(u64, Line)> = Vec::new();
    let mut numbered = 0;
    for raw in text.split('\n').filter(|l| !l.trim().is_empty()) {
        let value: Option<Value> = serde_json::from_str(raw).ok();
        // Counted before its body is read, so how well this haest reads
        // message bodies never moves a number.
        let at = match counted(value.as_ref()) {
            Counted::Numbered(n) => {
                numbered = numbered.max(n);
                n
            }
            Counted::Placed => {
                numbered += 1;
                numbered
            }
            Counted::Other => numbered,
        };
        let line = line_of(value);
        if let Line::Record(record) = &line
            && let SessionRecord::Rewind { to, .. } = **record
        {
            lines.retain(|(at, l)| !dropped(l, *at, to));
        }
        if !matches!(line, Line::Foreign) {
            lines.push((at, line));
        }
    }
    Live { lines, numbered }
}

/// What a line is to the count of a file's messages.
enum Counted {
    /// A `message` line written with its number, `n`.
    Numbered(u64),
    /// A `message` line with none (from before haest wrote one): its place
    /// among the message lines is its number.
    Placed,
    /// Any other line, one that is not JSON among them.
    Other,
}

/// What `line` (None: not JSON) is to the count, read from its `type` and
/// `n` alone.
fn counted(line: Option<&Value>) -> Counted {
    let Some(line) = line.filter(|l| l.get("type").and_then(Value::as_str) == Some("message"))
    else {
        return Counted::Other;
    };
    match line.get("n").and_then(Value::as_u64) {
        Some(n) => Counted::Numbered(n),
        None => Counted::Placed,
    }
}

/// Whether a rewind to `to` drops `line`, written when `at` messages were.
fn dropped(line: &Line, at: u64, to: u64) -> bool {
    let Line::Record(record) = line else {
        return false;
    };
    matches!(
        **record,
        SessionRecord::Message { .. } | SessionRecord::Compaction { .. }
    ) && at > to
}

/// The number of the last message a rewind to message `number` of the
/// session file `text` keeps: `number` itself, or, when it is an answer
/// with tool calls or one of their results, the last of the results right
/// after that answer which answer its calls, so no call is cut from its
/// result.
///
/// ```
/// use haest_core::session::{RewindError, rewind_point};
///
/// let file = [
///     r#"{"type":"message","t":1,"message":{"role":"user","content":"hi"}}"#,
///     r#"{"type":"message","t":2,"message":{"role":"user","content":"again"}}"#,
///     r#"{"type":"rewind","t":3,"to":1}"#,
/// ]
/// .join("\n");
/// assert_eq!(rewind_point(&file, 1)?, 1);
/// // Message 2 was dropped by the rewind: nothing to stop at.
/// assert!(matches!(rewind_point(&file, 2), Err(RewindError::UnknownMessage { number: 2 })));
/// # Ok::<(), RewindError>(())
/// ```
///
/// # Errors
///
/// [`RewindError::UnknownMessage`] when the session holds no message of
/// that number (never written, or dropped by an earlier rewind), or it is
/// a tool change.
pub fn rewind_point(text: &str, number: u64) -> Result<u64, RewindError> {
    let live = live_lines(text);
    let messages: Vec<(u64, &Message)> = (live.lines.iter())
        .filter_map(|(n, line)| match line {
            Line::Record(r) => match &**r {
                SessionRecord::Message { message, .. } => Some((*n, message)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let unknown = || RewindError::UnknownMessage { number };
    let at = (messages.iter())
        .position(|(n, _)| *n == number)
        .ok_or_else(unknown)?;
    // The answer whose results a cut here must keep whole.
    let answer = match messages[at].1 {
        Message::ToolChange(_) => return Err(unknown()),
        Message::User(_) => return Ok(number),
        Message::Assistant(a) => Some(a),
        Message::Tool(_) => messages[..at].iter().rev().find_map(|(_, m)| match m {
            Message::Assistant(a) => Some(a),
            _ => None,
        }),
    };
    let Some(answer) = answer else {
        return Ok(number);
    };
    let mut last = number;
    for (n, m) in &messages[at + 1..] {
        match m {
            Message::Tool(r) if answer.tool_calls().any(|c| c.id == r.tool_call_id) => last = *n,
            _ => break,
        }
    }
    Ok(last)
}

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

#[cfg(test)]
mod tests;
