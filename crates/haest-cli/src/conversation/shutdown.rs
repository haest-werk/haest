//! What haest stops as it exits, and the line it says for each kind of
//! stop: the background jobs and Code programs it killed or left for a
//! resume, the subagents it stopped or suspended.

use crate::{render::counted, term::Runtime};

/// haest is exiting: what it started stopped (the background jobs' process
/// groups gone before the runtime shuts down) and the session on disk, each
/// stop said.
pub(super) async fn shutdown(rt: &Runtime) {
    let stopped = rt.shut_down().await;
    let said: [(usize, StopLine); 6] = [
        (stopped.programs, |n| {
            let programs = counted(n, "Code program");
            format!("Stopped {programs} running in the background.")
        }),
        (stopped.subagents, |n| {
            format!("Stopped {}.", counted(n, "subagent"))
        }),
        (stopped.jobs, |n| {
            format!("Killed {}.", counted(n, "background job"))
        }),
        (stopped.released, |n| {
            let jobs = counted(n, "background job");
            format!("Left {jobs} running for this turn's resume (--resume).")
        }),
        (stopped.suspended, |n| {
            let agents = counted(n, "subagent");
            format!("Suspended {agents}: each goes on at this turn's resume (--resume).")
        }),
        (stopped.suspended_programs, |n| {
            let programs = counted(n, "Code program");
            format!(
                "Suspended {programs} running in the background: each runs again at this turn's resume (--resume)."
            )
        }),
    ];
    for (n, line) in said.into_iter().filter(|(n, _)| *n > 0) {
        rt.hooks().info(&line(n));
    }
}

/// The line [`shutdown`] says for one kind of stop, from how many stopped.
type StopLine = fn(usize) -> String;
