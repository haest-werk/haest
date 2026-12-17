//! Signals to the children's process groups ([`signal_group`]), and the
//! SIGKILL that takes a whole group, even one that forks as it is killed.

use std::time::{Duration, Instant};

/// The group a child of `pid` leads, if `pid` can be one: never 0 (kill(0)
/// is the caller's own group) or 1 (kill(-1) is every process the caller may
/// signal, and init leads no child's group).
pub(crate) fn group_of(pid: u32) -> Option<libc::pid_t> {
    libc::pid_t::try_from(pid).ok().filter(|p| *p > 1)
}

/// `sig` to a child's whole process group (the child, and everything it
/// spawned).
///
/// `pid` is the id of a child that leads its own group, as every child on
/// the list does; when the group is gone already, the process alone is
/// signalled. A pid of 0 or 1 is refused and nothing is signalled:
/// `kill(0)` is the caller's own group, `kill(-1)` every process the caller
/// may signal. Errors are ignored: a process that has exited is the goal.
/// Only while the child is not reaped: a reaped pid may already be another
/// process's.
///
/// SIGKILL takes the whole group, even one that forks as it is killed. On
/// macOS one kill(2) of a group misses a child a member is forking at that
/// moment, and that child runs on (a durable job's pipe reader, its
/// wrapper gone, waited on its pipe for days). Linux's fork refuses to
/// finish under a group signal, so there one kill is the whole of it.
/// Elsewhere SIGKILL goes again until none of the group runs (a second at
/// most), on a thread of its own, so the call returns after the first
/// kill and blocks no async worker. Those rounds end with the process: one
/// that exits at once keeps only the first kill, and so does a caller in
/// the group it kills (a job's wrapper ending its own group), which the
/// first SIGKILL ends: there, a member forking at that moment can escape.
/// Where no thread can start, the rounds run in the call, so call it
/// holding no lock.
pub fn signal_group(pid: u32, sig: libc::c_int) {
    if let Some(pgid) = signal_once(pid, sig)
        && sig == libc::SIGKILL
    {
        rounds_apart(pgid);
    }
}

/// [`rounds`] for group `pgid`, just SIGKILLed, on a thread of their own;
/// in the caller only where no thread can start, so call it holding no
/// lock.
pub(super) fn rounds_apart(pgid: libc::pid_t) {
    if !FORK_ESCAPES_KILL {
        return;
    }
    let apart = std::thread::Builder::new()
        .name("haest-kill-group".into())
        .spawn(move || rounds(vec![pgid]));
    if apart.is_err() {
        rounds(vec![pgid]);
    }
}

/// [`signal_group`]'s first kill: the group's id when it reached a
/// member. When the group is gone already, the process alone: only an
/// unreaped child can still be there (its callers wait on it last), so
/// that reaches it and nothing else.
pub(super) fn signal_once(pid: u32, sig: libc::c_int) -> Option<libc::pid_t> {
    let pgid = group_of(pid)?;
    if kill(-pgid, sig) {
        return Some(pgid);
    }
    kill(pgid, sig);
    None
}

/// Whether one kill(2) of a process group can miss a child a member forks
/// at that moment: everywhere but Linux, whose fork refuses to finish once
/// a group signal is pending (`copy_process`), so the child is killed too.
const FORK_ESCAPES_KILL: bool = cfg!(not(any(target_os = "linux", target_os = "android")));

/// How long [`rounds`] goes on, for all its groups together: far longer
/// than a killed member takes to die, so only a machine that stalls ends it
/// with a fork under way.
const KILL_BUDGET: Duration = Duration::from_secs(1);

/// The rounds after a first SIGKILL to each of `groups`: where
/// [`FORK_ESCAPES_KILL`], SIGKILL again a millisecond apart to each group
/// until none of it runs (the kill fails: ESRCH once all are gone, EPERM on
/// macOS while only zombies are left), [`KILL_BUDGET`] at most for all of
/// them. Each round outlasts the forks the last one cut into: a member that
/// was forking ends only once its fork is done, and its child is then in
/// the group for the next round. On Linux none: its fork shuts the race,
/// and there a zombie still counts as a member, so rounds would wait for
/// its reaping. Only groups are signalled, never a lone pid: a group's id
/// is not given to another process while it has a member, and a group
/// leaves the rounds at its first failed kill.
pub(crate) fn rounds(mut groups: Vec<libc::pid_t>) {
    if !FORK_ESCAPES_KILL {
        return;
    }
    let deadline = Instant::now() + KILL_BUDGET;
    while !groups.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
        groups.retain(|&pgid| kill(-pgid, libc::SIGKILL));
    }
}

/// kill(2): `sig` to `target`, a pid, or a group as its negated id.
/// Whether it reached a process (not ESRCH; on macOS not EPERM either,
/// which a group of zombies only gives).
#[expect(unsafe_code, reason = "kill(2) signals a process group; std cannot")]
pub(crate) fn kill(target: libc::pid_t, sig: libc::c_int) -> bool {
    // SAFETY: kill(2) takes plain integers and touches no memory of ours.
    unsafe { libc::kill(target, sig) == 0 }
}
