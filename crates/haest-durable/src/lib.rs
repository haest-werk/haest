//! EXPERIMENTAL: haest's durable runs, kept in the conversation's own
//! session file. It works and is tested, but needs more use before anyone
//! relies on it; its API may change in any release.
//!
//! Opt-in twice: a host that does not link this crate builds none of it, and
//! one that does turns it on per conversation (haest-runtime: the `durable`
//! setting, feature `durable`; the `haest` command: `--durable`). Nothing
//! here is on by default.
//!
//! haest-core holds the plug points: [`RunStore`](haest_core::run::RunStore),
//! [`Agent::run_durable`](haest_core::Agent::run_durable) and
//! [`Agent::resume_durable`](haest_core::Agent::resume_durable), each tool's
//! [`OnResume`](haest_core::tool::OnResume), and the records a durable turn
//! writes ([`haest_core::run`]). This crate is what keeps them on disk:
//!
//! - [`SessionRunStore`]: a run store that writes a turn's records into the
//!   session file beside the conversation's own, so a turn that a crash, a
//!   kill or a deploy stopped part way goes on where it stopped when the
//!   session is resumed: a model call whose answer landed is not paid again,
//!   a tool call whose result landed does not run again, and a call cut off
//!   is answered by its tool's `OnResume`.
//! - [`DurableSession`]: the turns of one session over it: the key each turn
//!   runs under, and the turn a resume goes on with.
//!
//! # Limitations
//!
//! - One session file holds one conversation's turns: a subagent's turn is
//!   not durable, and neither is a `parallel` or `pipeline` flow.
//! - A record lands when the session file's writer has written it: a tool
//!   with side effects runs only after its call is written, but a result
//!   still queued when the process is killed is lost, and its call is then
//!   answered as interrupted on resume (it ran once, never twice).
//! - Written means handed to the file system, not synced to the disk: a
//!   kill keeps it, a power cut may not.

mod session;
mod store;

pub use session::DurableSession;
pub use store::SessionRunStore;
