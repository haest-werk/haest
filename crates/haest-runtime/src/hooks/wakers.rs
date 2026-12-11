//! What can still wake the conversation once a turn ends ([`Wakers`]): the
//! work main started that reports back through the inbox.

use std::time::Instant;

use haest_code::BackgroundCode;
use haest_tools::{JobHub, SubagentHub};

/// Main's handles on the work it started that reports back through the
/// inbox: its subagents, its background jobs (Monitors among them) and its
/// Code programs in the background. Held by main's hooks only
/// ([`MainHooks`](super::MainHooks)): main's tools hold the same hub, so
/// holding it adds no cycle, and a subagent's hooks never ask.
#[derive(Clone)]
pub(crate) struct Wakers {
    pub(crate) subagents: SubagentHub,
    pub(crate) jobs: Option<JobHub>,
    pub(crate) background_code: Option<BackgroundCode>,
}

impl Wakers {
    /// Whether anything can still wake the conversation, as this host
    /// wakes it: an answer that is due ([`due`]) always; a plain background
    /// job's end only when `job_ends_wake` (the host runs a turn on its exit
    /// notice, [`Runtime::set_job_ends_wake`](crate::Runtime::set_job_ends_wake))
    /// and the job started in the turn that began at `turn_started`. A job
    /// an earlier turn started (a server left running) is not this turn's
    /// to wait on.
    pub(crate) fn can_wake(&self, turn_started: Instant, job_ends_wake: bool) -> bool {
        let jobs = self.jobs.as_ref();
        let started_now = || {
            let running = jobs.map(JobHub::running).unwrap_or_default();
            running.iter().any(|j| j.started >= turn_started)
        };
        due(&self.subagents, jobs, self.background_code.as_ref())
            || (job_ends_wake && started_now())
    }
}

/// An answer still due: a subagent's (one starting or running, or a
/// background one's not yet handed back); a Code program's in the
/// background; or a Monitor's lines and end ([`JobHub::monitoring`]).
/// Never a plain background job's end, which may never come (a server):
/// a host that waits for what is due does not wait for it.
pub(crate) fn due(
    subagents: &SubagentHub,
    jobs: Option<&JobHub>,
    background_code: Option<&BackgroundCode>,
) -> bool {
    let programs = background_code.is_some_and(|b| !b.idle());
    let monitors = jobs.is_some_and(JobHub::monitoring);
    !subagents.idle() || programs || monitors
}
