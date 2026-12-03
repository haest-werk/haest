//! Why a key's command gave no key.

use std::{process::ExitStatus, time::Duration};

use crate::key_answer::VERSION;

/// Why a `<NAME>_COMMAND` gave no key. Its Display is the reason
/// [`why_none`](haest_core::KeySource::why_none) gives after the variable's
/// name, and never quotes what the command printed: that may be a key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum KeyFailure {
    /// It is set, but the host has not turned key commands on: nothing ran.
    #[error("set, but key commands are off (Keys::with_key_commands turns them on)")]
    CommandsOff,
    /// `sh` did not start.
    #[error("its command could not start: {0}")]
    Spawn(String),
    /// Waiting for the command failed.
    #[error("waiting for its command failed: {0}")]
    Wait(String),
    /// It outlasted the timeout, and was stopped.
    #[error("its command did not finish in {0:?}")]
    Timeout(Duration),
    /// It ended, but something it left running held its output open past
    /// the timeout.
    #[error("its command's output did not end in {0:?}")]
    OutputHeld(Duration),
    /// It exited with a failure; `said` is the first line of its stderr.
    #[error("its command failed ({status}){}", said.as_deref().map(|l| format!(": {l}")).unwrap_or_default())]
    Exit {
        status: ExitStatus,
        said: Option<String>,
    },
    /// It printed nothing.
    #[error("its command printed nothing")]
    Empty,
    /// It printed JSON haest cannot use.
    #[error("its command printed JSON {0}")]
    Json(JsonFault),
    /// It printed a key that had expired this long ago.
    #[error("its command printed a key that expired already ({}s ago)", .0.as_secs())]
    ExpiredAlready(Duration),
    /// The key it printed has expired, and renewing it failed for this
    /// reason (boxed: a reason of the same type).
    #[error("{0}; the key it printed before has expired")]
    Expired(Box<KeyFailure>),
}

/// What is wrong with a command's JSON answer, finishing "printed JSON ...".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum JsonFault {
    /// Not JSON: serde_json's reason, which never quotes the input.
    #[error("haest cannot read ({0})")]
    Unreadable(String),
    #[error("of a version haest does not know (it reads {VERSION})")]
    Version,
    /// The field is there, but empty or not a string.
    #[error("whose \"{0}\" is not a string with something in it")]
    NotText(&'static str),
    #[error("with no \"key\" string")]
    NoKey,
    #[error("with both expires_at and expires_in")]
    BothExpiries,
    #[error("whose expires_at is neither Unix seconds nor an RFC 3339 time")]
    ExpiresAt,
    #[error("whose expires_in is not a number of seconds")]
    ExpiresIn,
}
