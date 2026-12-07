//! The first frame without the history: the ring's frames alone, and why,
//! said in place of the ring's gap.

use haest::{
    session::{Body, Frame},
    wire::{Envelope, Level, Outbound},
};

use super::HISTORY_WAIT;

/// Why the first frame is the ring's frames alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Alone {
    /// A turn ran as the terminal attached, or started as it did.
    Running,
    /// The history did not come in [`HISTORY_WAIT`]: a host's job or an
    /// idle tick holds the session.
    Busy,
    /// The session refused the history, saying why.
    Refused(String),
    /// The session sent a history this haest cannot read.
    Unreadable,
    /// The session's snapshot could not be read: whether a turn runs is
    /// not known, so the history was not asked.
    Unknown,
    /// The stream ended before the history came.
    Ended,
}

impl Alone {
    /// What the first frame says in place of the ring's gap.
    pub(super) fn said(&self) -> String {
        let why = match self {
            Self::Running => "a turn runs, and the session gives them only between turns. haest attach again once it ends shows them".to_owned(),
            Self::Busy => format!(
                "the session is busy (a command, or its own work between turns) and did not give them in {} s. haest attach again once it is idle shows them",
                HISTORY_WAIT.as_secs()
            ),
            Self::Refused(why) => format!("the session did not give them ({why})"),
            Self::Unreadable => "the session sent a history this haest cannot read".to_owned(),
            Self::Unknown => "the session did not say how it stands, so they were not asked for. haest attach again shows them".to_owned(),
            Self::Ended => "the session ended before it gave them".to_owned(),
        };
        format!("Earlier turns are not shown: {why}.")
    }
}

/// The ring's `frames` alone: a gap it starts with says what it is here,
/// `why`.
pub(super) fn ring_alone(sid: &str, mut frames: Vec<Frame>, why: &Alone) -> Vec<Frame> {
    if let Some(first) = frames.first_mut()
        && matches!(first.body, Body::Wire(Outbound::Gap { .. }))
    {
        let notice = Outbound::Notice {
            level: Level::Info,
            text: why.said(),
        };
        *first = Envelope::connection(sid, first.seq, Body::Wire(notice));
    }
    frames
}
