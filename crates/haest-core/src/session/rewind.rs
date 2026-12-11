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
//!
//! The file's highest number is what the next message after a restart
//! takes one past, so a number lost at its tail must still be read: a line
//! torn after its `n` (the writer puts it before the body) still counts
//! it. A write that left no bytes, or tore before its `n` was whole, leaves
//! nothing to read: after a restart its number is given out again, to the
//! next message, while a peer may still name the lost one by it.

use std::{io, path::PathBuf};

use serde_json::Value;

use super::{Line, SessionRecord, line_of};
use crate::{
    media::placeholder::put_back,
    messages::{Message, Usage},
};

mod cut;
pub use cut::Cut;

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
    /// How many answers the file holds, and what they used: the dropped
    /// ones too, since what they spent stays spent.
    pub(crate) answer_count: u64,
    pub(crate) answer_usage: Usage,
    /// The `t` of the file's first record that has one.
    pub(crate) started_ms: Option<u64>,
}

/// `text`'s lines with what each `rewind` record dropped taken out: the
/// messages written before it whose number is past the one it names, and
/// the compactions and history edits written after that message (what they
/// summarised or replaced is gone with it). Everything else stays, the `rewind` records among it.
/// A rewind to a number the file never had drops nothing.
///
/// A history edit's media are placeholders: each gets its data back from
/// the `message` lines before it ([`put_back`]). One that names data none
/// holds makes the edit's line [`Line::Corrupt`].
pub(crate) fn live_lines(text: &str) -> Live {
    let mut lines: Vec<(u64, Line)> = Vec::new();
    let mut numbered = 0;
    let (mut answer_count, mut answer_usage) = (0, Usage::default());
    let mut started_ms = None;
    for raw in text.split('\n').filter(|l| !l.trim().is_empty()) {
        let value: Option<Value> = serde_json::from_str(raw).ok();
        // Counted before its body is read, so how well this haest reads
        // message bodies never moves a number.
        let at = match counted(value.as_ref(), raw) {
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
        let t = (value.as_ref()).and_then(|v| v.get("t")?.as_u64());
        let mut line = line_of(value);
        let mut unheld = false;
        if let Line::Record(record) = &mut line {
            started_ms = started_ms.or(t);
            match &mut **record {
                SessionRecord::Rewind { to, .. } => {
                    let to = *to;
                    lines.retain(|(at, l)| !dropped(l, *at, to));
                }
                SessionRecord::Message {
                    message: Message::Assistant(answer),
                    ..
                } => {
                    answer_count += 1;
                    answer_usage += &answer.usage;
                }
                SessionRecord::History { messages, .. } => {
                    unheld = put_back(messages, lines.iter().filter_map(message_of)).is_err();
                }
                _ => {}
            }
        }
        if unheld {
            line = Line::Corrupt;
        }
        if !matches!(line, Line::Foreign) {
            lines.push((at, line));
        }
    }
    Live {
        lines,
        numbered,
        answer_count,
        answer_usage,
        started_ms,
    }
}

/// The message a `message` line holds.
fn message_of((_, line): &(u64, Line)) -> Option<&Message> {
    match line {
        Line::Record(record) => match &**record {
            SessionRecord::Message { message, .. } => Some(message),
            _ => None,
        },
        _ => None,
    }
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

/// What a line is to the count, read from its `type` and `n` alone: from
/// `value` when it is JSON, else from the text `raw` of a torn one.
fn counted(value: Option<&Value>, raw: &str) -> Counted {
    let Some(value) = value else {
        return torn_number(raw).map_or(Counted::Other, Counted::Numbered);
    };
    if value.get("type").and_then(Value::as_str) != Some("message") {
        return Counted::Other;
    }
    match value.get("n").and_then(Value::as_u64) {
        Some(n) => Counted::Numbered(n),
        None => Counted::Placed,
    }
}

/// The `n` a torn `message` line still carries. The writer puts `type`,
/// `t` and `n` before the body, so a line torn in its body keeps its whole
/// number; one torn before the number ends gives none (a number cut short
/// would read as a smaller one).
fn torn_number(raw: &str) -> Option<u64> {
    let head = raw
        .split_once(r#""message":"#)
        .map_or(raw, |(head, _)| head);
    let fields = head.strip_prefix(r#"{"type":"message","#)?;
    let (_, after) = fields.split_once(r#""n":"#)?;
    let end = after.find(|c: char| !c.is_ascii_digit())?;
    let ended = after[end..].starts_with(',');
    ended.then(|| after[..end].parse().ok()).flatten()
}

/// Whether a rewind to `to` drops `line`, written when `at` messages were.
fn dropped(line: &Line, at: u64, to: u64) -> bool {
    let Line::Record(record) = line else {
        return false;
    };
    matches!(
        **record,
        SessionRecord::Message { .. }
            | SessionRecord::Compaction { .. }
            | SessionRecord::History { .. }
    ) && at > to
}

/// The number of the last message a rewind to message `number` of the
/// session file `text` keeps: the last of the tool results right after it,
/// so no call is cut from its result (a call this haest cannot read
/// included), or `number` itself when none follows.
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
    if let Message::ToolChange(_) = messages[at].1 {
        return Err(unknown());
    }
    // Every result right after it, whichever call each answers: one of a
    // call this haest cannot read (a part a newer haest added) is kept too,
    // and replay pairs results with calls, so this never does.
    let results = (messages[at + 1..].iter()).take_while(|(_, m)| matches!(m, Message::Tool(_)));
    Ok(results.last().map_or(number, |(n, _)| *n))
}

#[cfg(test)]
mod tests;
