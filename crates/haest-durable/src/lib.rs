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
//!   waits for; [`DurableSession::wake`] records what woke it ([`Woken`]).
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
//!   signalled), is watched again: TaskStop kills its process group, and
//!   its end reaches the model through the inbox (with the end of what it
//!   printed), as any job's;
//! - a job that ended while no process held it is reported to the model
//!   with its exit code and the end of what it printed that the model had
//!   not read; so is one whose end was recorded but whose notice the model
//!   never took in (a stop came first): an end counts as told once main
//!   takes its notice in (`JobHub::taken_in`, which haest-runtime calls
//!   for each of main's user messages);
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
//! # Subagents that go on
//!
//! A durable turn's subagents keep durable runs of their own. haest-tools'
//! `SubagentHub` runs each under its Agent call's run's key and its name
//! ([`RunKey::child`](haest_core::run::RunKey::child), `<id>/<n>/<name>`),
//! and [`SessionRunStore`] keeps such a run, a key under one of its turns,
//! in a file of its own beside the session file (`<id>.d/runs/`, the key
//! below the session id, escaped: `1%2Fscout-1.jsonl`), the same records
//! as a turn's: the session file holds one run at a time, the turn's. The
//! Agent call records the subagent before it runs (its name, key, model,
//! prompt, budget, and whether it runs in the background); one whose start
//! cannot be recorded never runs.
//!
//! When a turn is suspended, its subagents are suspended with it
//! ([`AgentControl::suspend`](haest_core::AgentControl::suspend)), not
//! stopped: their runs stay unfinished, and a foreground Agent call keeps
//! no result ([`ToolOutput::open_if_suspended`](haest_core::ToolOutput::open_if_suspended)).
//! What had reached one that it had not read, foreground or background, is
//! recorded with it and read first when it goes on. A resumed session goes
//! on with each under the same name:
//!
//! - a foreground subagent when its Agent call does, in the resumed turn
//!   (the call looks it up, `ResumeCall::Lookup`): from its own run, so a
//!   model call whose answer landed is not paid again, a tool call whose
//!   result landed does not run again, and a call cut off is answered by
//!   its tool's `OnResume`; one whose run had ended answers how it ended,
//!   no model asked;
//! - a background subagent as the session opens (`SubagentHub::adopt`,
//!   from [`SessionRunStore::tool_records`], which reads the run files
//!   too); its Agent call answers from its record, and its answer reaches
//!   main once (a record says it was handed over, written when its starter
//!   read it); an answer for a foreground subagent not back yet waits for
//!   it, and goes to main at once for one whose call had its answer before
//!   the stop (it does not come back);
//! - SendMessage and StopAgent reach a subagent that went on, a new
//!   subagent never gets the name of one from before the stop, and a
//!   subagent's background jobs survive as main's do.
//!
//! When a subagent ends with the turn: the rule is the jobs' rule. After a
//! turn that ENDED the host stops its subagents for good, as it always did
//! (none comes back at a resume); after one NOT OVER it suspends them
//! (haest-runtime's `ShutDown::suspended`). Either way it waits for them,
//! 3 s at most, so each one's run records where it stopped. A turn the
//! host suspended stays the conversation's last turn: haest-runtime starts
//! no turn of main's own after it (an answer that comes waits for the
//! resume), so the resume goes on with it. After a fresh session
//! ([`SessionRunStore::set_file`]), a run of the old session keeps its file
//! in the old session's dir, never in the new session's file.
//! A subagent's run goes on with its turn's, so it never waits: `Wait` is
//! main's only.
//!
//! # Limitations
//!
//! - A `parallel` or `pipeline` flow is not durable: a resumed turn answers
//!   a call of one a stop cut off as interrupted.
//! - A record lands when the session file's writer has written it: a tool
//!   with side effects runs only after its call is written, but a result
//!   still queued when the process is killed is lost, and its call is then
//!   answered as interrupted on resume (it ran once, never twice).
//! - Written means handed to the file system, not synced to the disk: a
//!   kill keeps it, a power cut may not.
//! - [`TimerWaker`] lives in the process: nothing wakes a waiting
//!   conversation while no process runs it; the next one that does arms it
//!   again, and a wait whose time passed goes on at once. Schedules (cron)
//!   are haest-runtime's loops, which keep their own `tool_state` records
//!   in this file and are timed by the session, not by a waker.
//! - Background jobs, as built: a job's told end is noted without waiting
//!   for the disk, so a kill right after main took it in may tell it
//!   again. A read is noted so too: one lost to a kill shows its output
//!   again. The model reads the last 1 MB of a job's output at most, and
//!   the file is cut back past 64 MB (checked each second). A job haest
//!   killed leaves no files; any other ended job's files stay until the
//!   model has read all it printed, or 16 newer jobs ended, cut down to the
//!   last 1 MB it has not read, and are kept when the start was cut off
//!   (the job may run yet). A job whose session is not resumed within its
//!   lease is killed and reported so (`killed when its lease ran out`); the
//!   lease is fixed at one hour. A job is taken on only by a resume of the
//!   session it was started in: one started before a `/clear` stays with
//!   the old session. Each job runs under a small bash wrapper with a
//!   watchdog and an output writer beside it, three processes more than a
//!   job on pipes; a signal sent to the job's group other than TERM, HUP,
//!   INT, QUIT, USR1, USR2, PIPE or ALRM can end them. On systems other
//!   than macOS and Linux every job runs on pipes.
//! - Subagents, as built: a background answer is noted handed over as its
//!   starter reads it, without waiting for the disk, so a kill right after
//!   may hand it over again at the resume. A SendMessage to main queued
//!   when its turn is suspended is not kept (a job's end is: it is told
//!   again). A foreground subagent whose turn the human interrupted keeps
//!   an unfinished run nothing goes on with (its call already has the
//!   answer it had so far). A subagent that goes on takes its seat again
//!   without the caps' check (it counted when it started), and its
//!   budget's time and spend are not checked again. A host that runs a
//!   subagent on deps of its own (`MemberRun::deps`) makes it durable only
//!   when those deps have a run store. A subagent's own subagents (a
//!   `max_agent_depth` above one) take the same path, one level of it
//!   tested. A resume of an old session in another process while this one
//!   still runs that session's subagents (after a `/clear`) has two
//!   writers on their files. A run file is never removed: it stays beside
//!   the session file, as the session file stays. What a subagent had not
//!   read at a kill (no suspend) is lost, and what was kept for it is read
//!   again when it is killed before its next suspend. A background answer
//!   that reaches a foreground subagent after it finished goes into that
//!   answer unread and is not noted handed over: a later suspend and resume
//!   gives it to main again. At depth 3 or more, or after a kill with no
//!   turn left open, an answer for a foreground subagent of a background
//!   one that goes on can reach main before it is back. A host's
//!   `start_member` that refuses a subagent that goes on drops the answers
//!   that waited for it. An answer that waits for a foreground subagent not
//!   back yet does not end main's `Wait` early.

mod session;
mod store;
mod time;
mod timer;
mod wait;
mod waiting;

pub use session::{DurableSession, WakeError};
pub use store::SessionRunStore;
pub use timer::{MAX_SLEEP, TimerWaker};
pub use wait::{WAIT_TOOL_NAME, WaitTool};
pub use waiting::{MAX_PAYLOAD_BYTES, Waiting, Woken};
