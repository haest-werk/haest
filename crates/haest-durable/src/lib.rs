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
//! # Background jobs that outlive the process
//!
//! A durable run's background jobs (Bash `run_in_background`) survive the
//! process too, where the workspace can detach them
//! ([`Workspace::detach`](haest_core::workspace::Workspace::detach): the
//! real one, on macOS and Linux). haest-tools' job hub
//! (`JobHub::set_durable`) starts such a job
//! with its output going to a file in the session's own dir
//! ([`SessionRunStore::dir`], `<id>.d/jobs/`) instead of a pipe, and the Bash
//! call records it through its `Recorder` before the model hears it started:
//! the job's id and command, its files, and its process, as the pid and the
//! time the system says that process started. Reads are noted as the model
//! makes them; the job's end is recorded once the model is told of it.
//!
//! A resumed session reads every tool record back
//! ([`SessionRunStore::tool_records`]) and hands them to the hub
//! (`JobHub::adopt`):
//!
//! - a job still running, the same process (its pid AND its start time: a
//!   pid the system gave another process since is never taken for it, never
//!   signalled), is watched again: BashOutput reads what it printed since
//!   the model last read, KillShell kills its process group, and its end
//!   reaches the model through the inbox, as any job's;
//! - a job that ended while no process held it is reported to the model
//!   with its exit code and the end of what it printed that the model had
//!   not read;
//! - a job whose end is not known (its process is gone and it left no exit
//!   code: killed from outside, the machine went down; or the process died
//!   while starting it) is reported as not known, never guessed.
//!
//! When a job ends with the turn: a turn that ENDED (an answer, a cap, the
//! human's interrupt) takes its jobs with it when the host stops, as it
//! always did. A turn that is NOT OVER when the host stops (a supervisor
//! suspended it, it failed, or it waits) leaves its jobs running, for the
//! resume (haest-runtime's `release_jobs`). No job runs on for good: each
//! one holds a lease, renewed while a process watches it, and kills its own
//! process group once nothing renewed it for an hour (`JOB_LEASE`). A job
//! that ends kills what it left running in its group.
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
//!   again, and a wait whose time passed goes on at once. Schedules (cron)
//!   are not built.
//! - Background jobs, as built: a job's end the model is told of is
//!   recorded as it is queued for the model; a process stopped before the
//!   turn that tells it ran loses the telling (a resume does not tell it
//!   again, and the job is not in the new process's list). A read is noted
//!   without waiting for the disk, so one lost to a kill shows its output
//!   again. A job's output file grows for as long as it runs (the model
//!   reads the last 1 MB at most); it is removed once the job's end is
//!   recorded, and kept when the start was cut off (the job may run yet).
//!   A job whose session is not resumed within its lease is killed and
//!   reported so (`killed when its lease ran out`); the lease is fixed at
//!   one hour. A job is taken on only by a resume of the session it was
//!   started in: one started before a `/clear` stays with the old session.
//!   A job a subagent starts runs on pipes (a subagent's turn is not
//!   durable). Each job runs under a small bash wrapper with a watchdog
//!   beside it, two processes more than a job on pipes; on systems other
//!   than macOS and Linux every job runs on pipes.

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
