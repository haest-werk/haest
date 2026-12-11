//! What can still wake the conversation once a turn ends ([`Wakers`]): the
//! work main started that reports back through the inbox.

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
    /// Whether anything can still wake the conversation: an answer that is
    /// due ([`due`]), or a background job's end, whose exit notice goes to
    /// the inbox. A job that never ends (a server) counts as long as it
    /// runs.
    pub(crate) fn can_wake(&self) -> bool {
        let jobs = self.jobs.as_ref();
        due(&self.subagents, jobs, self.background_code.as_ref())
            || jobs.is_some_and(|j| !j.running().is_empty())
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
