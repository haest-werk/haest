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
//!   runs under, the turn a resume goes on with, and what a turn that waits
//!   waits for.
//! - [`WaitTool`]: the model waits until a time or for an event; its turn
//!   ends [`Waiting`](haest_core::StopReason::Waiting) and goes on when the
//!   host resumes it, after a restart too. [`Waiting`] reads what a run
//!   waits for and records what woke it ([`Woken`]).
//! - [`TimerWaker`]: the default [`Waker`](haest_core::run::Waker), tokio
//!   timers in the process; a host's scheduler can stand in for it.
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
//! - [`TimerWaker`] lives in the process: nothing wakes a waiting
//!   conversation while no process runs it; the next one that does arms it
//!   again, and a wait whose time passed goes on at once. A background job
//!   started before a restart is gone after it, so a wait for one never
//!   hears it end. Schedules (cron) are not built.

mod session;
mod store;
mod time;
mod timer;
mod wait;
mod waiting;

pub use session::DurableSession;
pub use store::SessionRunStore;
pub use timer::{MAX_SLEEP, TimerWaker};
pub use wait::{WAIT_TOOL_NAME, WaitTool};
pub use waiting::{MAX_PAYLOAD_BYTES, Waiting, Woken};
