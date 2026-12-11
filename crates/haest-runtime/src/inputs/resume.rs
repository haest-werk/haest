//! Which session a run writes, and what a resumed one goes on with.

/// Which session a run writes: a new one, or a saved one it goes on with.
///
/// The run holds its session for itself until it is dropped: a resume of a
/// session another run writes fails with
/// [`SessionFileError::InUse`](crate::SessionFileError::InUse), on the real
/// disk and on any host file system with locks
/// ([`Fs::try_lock`](haest_core::fs::Fs::try_lock)). On a file system with
/// no locks the run goes on unlocked, and nothing is said. The real disk
/// counts as that a file system whose `flock(2)` fails with `ENOLCK` or as
/// not supported, and an NFS client that refuses it (`EBADF`) on a lock
/// file it could open only to read. Where taking the lock fails otherwise,
/// the run goes on unlocked and the [`Ui`](crate::Ui) is warned that
/// another run could write the session too. The warning comes for each
/// session the run holds, so again at each
/// [`Runtime::clear`](crate::Runtime::clear). Where a new session's lock
/// file could not be made for a reason its own file then fails on too (no
/// sessions dir, a full disk), it comes just before that error.
///
/// More ways to pick one may come (a fork of one): a `match` has a `_` arm.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Resume {
    /// A new session.
    #[default]
    New,
    /// The session written last of those that started in the settings' `cwd`.
    Latest,
    /// The saved session with this id ([`SessionInfo::id`](crate::SessionInfo::id)).
    Id(String),
}

/// What a host decides per run, beside the settings: which session to write,
/// which model and effort a resumed one goes on with, and how the host
/// serves the conversation.
///
/// The default is a new session on the settings' model and effort, served
/// for as long as the host runs; a resume goes on with the session's own.
///
/// ```
/// use haest_runtime::{BuildOptions, OnResume, Prefer, Resume};
///
/// // `-r -m a:b`: the latest session, on the model the flag picked.
/// let opts = BuildOptions {
///     resume: Resume::Latest,
///     on_resume: OnResume { model: Prefer::Settings, effort: Prefer::Saved },
///     ..BuildOptions::default()
/// };
/// assert_ne!(opts.on_resume, OnResume::default());
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildOptions {
    /// The session to write: a new one, or one to go on with.
    pub resume: Resume,
    /// Which model and effort a resume goes on with. A new session starts
    /// on the settings' either way.
    pub on_resume: OnResume,
    /// The host ends the conversation once its turn is over and nothing is
    /// due (print mode: it waits for a subagent's answer, never for a
    /// background job's end). False (the default): the host serves the
    /// conversation on, and runs a turn on each job's exit notice. While a
    /// job the turn started runs, a reply with no tool call is then no real
    /// end of the turn (the quiet nudge, PLAN D101): the job's end wakes
    /// the conversation. With this set, nothing will.
    pub settles_when_idle: bool,
}

/// Which model and which effort a resumed session goes on with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OnResume {
    /// The model.
    pub model: Prefer,
    /// The effort.
    pub effort: Prefer,
}

/// Which of two a resume goes on with: the one the session saved, or the
/// settings' one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Prefer {
    /// The one the session saved (the settings' when it saved none).
    #[default]
    Saved,
    /// The settings' one, asked for on purpose for this run (a flag). It is
    /// recorded in the session, so the next resume goes on with it too.
    Settings,
}
