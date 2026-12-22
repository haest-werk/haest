//! What can still wake the conversation once a turn ends ([`Wakers`]): the
//! work main started that reports back through the inbox.

use haest_code::BackgroundCode;
use haest_core::run::RunKey;
use haest_tools::{JobHub, SubagentHub};

use crate::loops::LoopHub;

/// Main's handles on the work it started that reports back through the
/// inbox: its subagents, its background jobs (Monitors among them) and its
/// Code programs in the background. Held by main's hooks only
/// ([`MainHooks`](super::MainHooks)): main's tools hold the same hub, so
/// holding it adds no cycle. A subagent's hooks never ask: they answer
/// for its own run, which nothing wakes once its turn ends.
#[derive(Clone)]
pub(crate) struct Wakers {
    pub(crate) subagents: SubagentHub,
    pub(crate) jobs: Option<JobHub>,
    pub(crate) background_code: Option<BackgroundCode>,
    /// Main's loops, with the `loops` setting on.
    pub(crate) loops: Option<LoopHub>,
    /// Main's automations, with the `automations` setting on.
    #[cfg(feature = "automations")]
    pub(crate) automations: Option<crate::automations::Automations>,
    /// The host ends the conversation once nothing is due
    /// ([`BuildOptions::settles_when_idle`](crate::BuildOptions::settles_when_idle)):
    /// a job's end wakes nothing.
    pub(crate) settles_when_idle: bool,
}

impl Wakers {
    /// Whether anything can still wake the conversation, as this host
    /// wakes it: an answer that is due ([`due`]) always, a yielded Bash
    /// call's end among them; a plain background job's end only where the
    /// host runs a turn on its exit
    /// notice (it does not settle when idle), and only a job the current
    /// turn started ([`JobHub::running_this_turn`]). A job an earlier turn
    /// started (a server left running) is not this turn's to wait on. An
    /// automation with a `prompt` step can, for as long as the host waits
    /// for it.
    pub(crate) fn can_wake(&self) -> bool {
        #[cfg(feature = "automations")]
        if (self.automations.as_ref())
            .is_some_and(|a| a.can_wake() && (!self.settles_when_idle || a.holds()))
        {
            return true;
        }
        let jobs = self.jobs.as_ref();
        due(
            &self.subagents,
            jobs,
            self.background_code.as_ref(),
            self.loops.as_ref(),
        ) || (!self.settles_when_idle && jobs.is_some_and(JobHub::running_this_turn))
    }
}

/// An answer still due: a subagent's (one starting or running, or a
/// background one's not yet handed back); a Code program's in the
/// background; news the model awaits of a job ([`JobHub::awaiting`],
/// T168): a Monitor's lines and end, or the end of a Bash call that
/// yielded into a job, each bounded by its own timeout; or a loop's next
/// run, scheduled ([`LoopHub::armed`], bounded by the loop's life). Never
/// the end of a job the model started with `run_in_background`, which may
/// never come (a server): a host that waits for what is due does not wait
/// for it.
pub(crate) fn due(
    subagents: &SubagentHub,
    jobs: Option<&JobHub>,
    background_code: Option<&BackgroundCode>,
    loops: Option<&LoopHub>,
) -> bool {
    let programs = background_code.is_some_and(|b| !b.idle());
    !subagents.idle()
        || programs
        || jobs.is_some_and(JobHub::awaiting)
        || loops.is_some_and(LoopHub::armed)
}

/// One of main's turns begins, with `run` the key of a durable run's turn:
/// the jobs it starts, and that run's from before, are its own
/// ([`JobHub::begin_turn`]).
pub(crate) fn begin_turn(jobs: Option<&JobHub>, run: Option<&RunKey>) {
    if let Some(jobs) = jobs {
        jobs.begin_turn(run);
    }
}
