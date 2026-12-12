//! Why a conversation could not be built ([`BuildError`]), why its session
//! file could not be opened or created ([`SessionFileError`]), and why a tool
//! could not be refused ([`UnknownTool`]).

use std::{fmt, io, path::PathBuf};

use haest_core::{ModelError, session::InvalidSessionId};

use crate::world::WorkspaceError;

/// Why [`build`](fn@crate::build) failed. It fails before any MCP server or mod
/// starts and before a new session's file is written, so there is nothing to
/// undo.
///
/// The `Display` of each is its cause's own, but
/// [`SubagentModel`](Self::SubagentModel)'s, which names the setting;
/// [`std::error::Error::source`] goes on down the chain.
///
/// A `match` on it has a `_` arm: haest may add a cause in a minor release.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BuildError {
    /// The session to resume is not there, cannot be read or is in use by
    /// another run, or a new session's file cannot be created.
    #[error(transparent)]
    SessionFile(#[from] SessionFileError),
    /// The model the conversation would start on cannot be used: the spec is
    /// malformed, its provider unknown, or the host hands in no key for it.
    #[error(transparent)]
    Model(#[from] ModelError),
    /// Subagents are on, and the model the `subagent_model` setting names
    /// ([`Settings::subagent_model_spec`](haest_settings::Settings::subagent_model_spec))
    /// cannot be used, for the same reasons as [`Model`](Self::Model).
    #[error("the subagent_model setting's model \"{spec}\" cannot be used")]
    SubagentModel {
        /// The setting's model spec.
        spec: String,
        /// Why it cannot be used.
        #[source]
        source: ModelError,
    },
    /// The workspace the settings pick cannot open.
    #[error(transparent)]
    Workspace(#[from] WorkspaceError),
}

/// Why the session file a run writes could not be opened, read or created.
/// (haest-session's `SessionError` is a running session's; this is its
/// file's.)
///
/// A `match` on it has a `_` arm: haest may add a cause in a minor release.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SessionFileError {
    /// The id to resume is not a session id; no file was looked for.
    #[error(transparent)]
    InvalidId(#[from] InvalidSessionId),
    /// A resume of the latest session ([`Resume::Latest`](crate::Resume::Latest)),
    /// and no saved session started in this dir.
    #[error("no saved session in {} to resume", cwd.display())]
    NoneToResume {
        /// The settings' `cwd`.
        cwd: PathBuf,
    },
    /// A resume by id ([`Resume::Id`](crate::Resume::Id)), and no session has it.
    #[error("no saved session \"{id}\"")]
    NotFound {
        /// The id, as given.
        id: String,
    },
    /// Another run is writing the session: it holds the session's lock
    /// until it ends (a second `haest -r` while the first still runs).
    /// Nothing was read or written.
    #[error("session \"{id}\" is in use by another run")]
    InUse {
        /// The session's id.
        id: String,
    },
    /// The saved session's file could not be read.
    #[error("reading the session {}", path.display())]
    Read {
        /// The session file.
        path: PathBuf,
        /// What the read hit.
        #[source]
        source: io::Error,
    },
    /// A new session's file could not be created.
    #[error("creating the session file {}", path.display())]
    Create {
        /// The session file.
        path: PathBuf,
        /// What the write hit.
        #[source]
        source: io::Error,
    },
}

/// EXPERIMENTAL (feature `durable`): why an event did not wake the
/// conversation ([`Runtime::wake`](crate::Runtime::wake)).
///
/// A `match` on it has a `_` arm: haest may add a cause in a minor release.
#[cfg(feature = "durable")]
#[cfg_attr(docsrs, doc(cfg(feature = "durable")))]
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WakeError {
    /// The conversation's turns are not durable (the `durable` setting is
    /// off): nothing ever waits.
    #[error("this conversation's turns are not durable: nothing waits")]
    Off,
    /// Nothing waits in the conversation now.
    #[error("nothing waits in this conversation")]
    NotWaiting,
    /// It waits for another event, or only for a time.
    #[error("the conversation waits for {}, not the event \"{event}\"", waits_for.as_deref().map_or_else(|| "a time".to_string(), |e| format!("the event \"{e}\"")))]
    OtherEvent {
        /// The event sent.
        event: String,
        /// The one it waits for; None when it waits only for a time.
        waits_for: Option<String>,
    },
    /// Something woke the wait already (its event came, or a message ended
    /// it), and the turn has not gone on yet: a second event would never be
    /// read, so it is refused.
    #[error(
        "the wait was woken already, and its turn goes on with what woke it: send this event \
         again once the turn waits again"
    )]
    Woken,
    /// The payload is bigger than a wait takes
    /// ([`MAX_PAYLOAD_BYTES`](haest_durable::MAX_PAYLOAD_BYTES) of JSON): the
    /// model reads it whole, so it is refused, and the turn still waits.
    #[error(
        "the payload is {bytes} bytes of JSON, over the {max} a wait takes: the model reads it \
         whole, so send a path or a link to the rest"
    )]
    TooBig {
        /// The payload's size, as JSON.
        bytes: usize,
        /// The most a wait takes.
        max: usize,
    },
    /// The wait's end is known not to be in the session file: it
    /// could not be written (a full disk), or the file does not show
    /// it after a write that reported success. It was not taken, and
    /// the turn still waits for it. A write that reported failure
    /// but landed whole is taken when the file shows it; when the
    /// file cannot be read to tell, the outcome is
    /// [`WakeError::Unknown`].
    #[error("the wait's end could not be recorded")]
    Record(#[from] haest_core::run::RecordError),
    /// The session file could not be read before anything was written:
    /// nothing was recorded, the turn still waits, and the same event can
    /// be sent again once the file reads.
    #[error("the session file cannot be read")]
    Read(#[source] io::Error),
    /// The write reported failure and the session file cannot be
    /// read to tell whether the wait's end landed: whether it was
    /// taken is unknown. Sending it again is safe: while the file
    /// cannot be read nothing is written ([`WakeError::Read`]), and once
    /// it reads, an event that landed is answered [`WakeError::Woken`].
    #[error(
        "the wake may or may not be recorded: the session file cannot be read; send it again \
         once it can, and an event that landed is answered as woken"
    )]
    Unknown,
}

/// A tool name [`Runtime::set_tool_refused`](crate::Runtime::set_tool_refused)
/// was handed that the conversation has no tool of.
///
/// Its message names the tool spelled the same in another case (`bash`:
/// `Bash`) and lists the first 20 of `known`, counting the rest: a
/// conversation with MCP servers may have hundreds.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}", unknown_tool(.name, .known))]
#[non_exhaustive]
pub struct UnknownTool {
    /// The name, as given.
    pub name: String,
    /// Every tool the conversation has, by name, in the order it offers them.
    pub known: Vec<String>,
}

/// How many of the known names [`UnknownTool`]'s message lists.
const LISTED: usize = 20;

fn unknown_tool<'a>(name: &'a str, known: &'a [String]) -> impl fmt::Display + 'a {
    fmt::from_fn(move |f| {
        write!(f, "no tool \"{name}\" here")?;
        if let Some(near) = known.iter().find(|k| k.eq_ignore_ascii_case(name)) {
            write!(f, " (did you mean \"{near}\"?)")?;
        }
        if known.is_empty() {
            return write!(f, "; the conversation has no tools");
        }
        let listed: Vec<&str> = known.iter().take(LISTED).map(String::as_str).collect();
        write!(f, "; the tools are: {}", listed.join(", "))?;
        match known.len().saturating_sub(LISTED) {
            0 => Ok(()),
            more => write!(f, " and {more} more"),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::UnknownTool;

    #[test]
    fn a_conversation_with_no_tools_says_so_and_ends_there() {
        let none = UnknownTool {
            name: "Bash".into(),
            known: Vec::new(),
        };
        let text = none.to_string();
        assert!(text.contains("no tools"), "{text}");
        assert!(!text.trim_end().ends_with(':'), "{text}");
    }
}
