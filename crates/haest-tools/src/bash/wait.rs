//! Waiting, the right way round. A series of `sleep 60; tail build.log`
//! calls burns steps seeing nothing new (T81). Where Bash can start
//! background jobs, and guidance is on, it says how to wait instead: one
//! call that exits once the condition holds, bounded by the call's timeout.
//!
//! It teaches the one wait that works for every agent and every front: a
//! subagent's job that ends after the subagent did is told to main, and
//! `-p` exits when the turn ends with a job the model started with
//! `run_in_background` still running (it waits for a Monitor, and for a
//! yielded call). Bash refuses no command for its shape: a foreground
//! `until` loop is that one wait. Past the yield (T93) it goes on as a
//! job, and stays the model's call (T168): bounded by the call's own
//! timeout, its end awaited, so every front, `-p` included, waits for it
//! and runs a turn on its exit notice.

/// What Bash's description says of background jobs and waiting, with
/// guidance on ([`BashOptions::with_guidance`](super::BashOptions::with_guidance)).
pub(super) const BACKGROUND: &str = " Set run_in_background for a command that keeps running while you go on (a server, a watcher, a long build); its id comes back at once. To wait until something is true, make it one call that exits once it is, within this call's timeout (`until grep -q ready app.log; do sleep 2; done`), never a series of calls that sleep and then check.";

/// What it says with guidance off: haest 0.8.0's text, byte for byte.
pub(super) const BACKGROUND_PLAIN: &str =
    " Set run_in_background for a command that should keep running (a server, a watcher).";
