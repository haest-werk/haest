//! Why a request to a haest got no reply ([`LinkError`]), and why one
//! never reached it ([`Unsent`]).

use haest::transport::TransportError;
use thiserror::Error;

/// Why a request to a haest got no reply. Show it with
/// [`report`](haest::core::error::report): a cause is its source.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum LinkError {
    /// The haest said no, in its own words.
    #[error("{why}")]
    Refused {
        /// What the haest said.
        why: String,
    },
    /// The haest gave the turn back unread (no turn read it: the person
    /// stopped first, or its second try also ended before reading it), so
    /// its text goes back into the composer. Which one, `why` says.
    #[error("not read: {why}")]
    Unread {
        /// What the haest said.
        why: String,
    },
    /// The request never reached the haest, so nothing of it ran: a turn's
    /// text goes back into the composer.
    #[error("not sent")]
    NotSent {
        /// Why.
        #[source]
        source: Unsent,
    },
    /// The socket could not be reached, or failed mid-request.
    #[error("the haest's socket failed")]
    Transport {
        /// What failed.
        #[source]
        source: TransportError,
    },
    /// A request that is not a turn got no answer in time.
    #[error("no answer in {secs} s")]
    NoAnswer {
        /// How long it waited.
        secs: u64,
    },
    /// `history`'s answer has no `seq`.
    #[error("history has no seq")]
    HistoryWithoutSeq,
    /// `history`'s messages are not a list.
    #[error("history's messages do not read")]
    HistoryMessages {
        /// Why they do not read.
        #[source]
        source: serde_json::Error,
    },
}

/// Why a request never reached its haest ([`LinkError::NotSent`]).
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Unsent {
    /// The connection it opened failed: the socket is gone or refused it.
    #[error("the haest's socket did not open")]
    Connect {
        /// What failed.
        #[source]
        source: TransportError,
    },
    /// The connection it opened took no `hello` in time.
    #[error("no hello in {secs} s")]
    NoHello {
        /// How long it waited.
        secs: u64,
    },
    /// Asked while a connection failed to open: it waited behind the
    /// request that opened it, which says why.
    #[error("asked while the connection failed to open")]
    Behind,
    /// Its write failed: the haest's end had closed (it exited).
    #[error("its write failed")]
    Write {
        /// What failed.
        #[source]
        source: TransportError,
    },
}

impl From<TransportError> for LinkError {
    fn from(e: TransportError) -> Self {
        match e {
            TransportError::Refused(why) => Self::Refused { why },
            TransportError::Unread(why) => Self::Unread { why },
            source => Self::Transport { source },
        }
    }
}
