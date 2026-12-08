//! Waiting, the right way round. A foreground `sleep 60; tail build.log`
//! holds the turn and sees nothing new until it ends; a model that polls a
//! background job that way burns turns doing nothing (T81). Where Bash can
//! start background jobs, and guidance is on, it says how to wait instead.
//!
//! Bash does not refuse such a command: a subagent's only way to wait is in
//! the foreground, and a test fixture's `until [ -e go ]` is the same shape.

/// What Bash's description says of background jobs and waiting, with
/// guidance on ([`BashOptions::with_guidance`](super::BashOptions::with_guidance)).
pub(super) const BACKGROUND: &str = " Set run_in_background for a command that keeps running (a server, a watcher, a long build): the call returns at once with the job's id, and you are told when it exits. To wait until something is true, run a command that exits once it is (`until grep -q ready app.log; do sleep 1; done`) in the background, then do other work or end your turn; never sleep in the foreground to wait.";

/// What it says with guidance off: haest 0.8.0's text, byte for byte.
pub(super) const BACKGROUND_PLAIN: &str =
    " Set run_in_background for a command that should keep running (a server, a watcher).";
