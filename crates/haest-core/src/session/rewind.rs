//! Cutting a session back to one of its messages: the records a `rewind`
//! leaves in force ([`live_lines`]), and the cut one may make
//! ([`rewind_point`]).
//!
//! A message's NUMBER is its place among the `message` records of its
//! session file, 1 first. Every record counts, the ones a rewind dropped
//! too, so a number names one message for the file's life: the file is
//! append-only, so the number is the same after a restart, and a message
//! after a rewind takes the next one, never a dropped one's.

use std::{io, path::PathBuf};

use super::{Line, SessionRecord, parse_line};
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
/// file order, and how many message records the file holds.
pub(crate) struct Live {
    /// Each line, with the number of messages written up to it (for a
    /// message, its own number). Blank and foreign lines are left out.
    pub(crate) lines: Vec<(u64, Line)>,
    /// How many message records the file holds, the dropped ones too: the
    /// number of the last one written.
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
        let line = parse_line(raw);
        if let Line::Record(record) = &line {
            match **record {
                SessionRecord::Message { .. } => numbered += 1,
                SessionRecord::Rewind { to, .. } => {
                    lines.retain(|(at, l)| !dropped(l, *at, to));
                }
                _ => {}
            }
        }
        if !matches!(line, Line::Foreign) {
            lines.push((numbered, line));
        }
    }
    Live { lines, numbered }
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

#[cfg(test)]
mod tests;
