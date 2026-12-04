//! The process groups of the children the real workspace runs now, in every
//! instance: what a host about to end ends first ([`end_children`]).
//!
//! A call lists its child's group as it starts it, and takes it off once it
//! has reaped the child ([`Group`]). A detached job never is listed: it is
//! meant to outlive this process (`detach.rs`).

use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use super::exec::signal_group;

/// How often [`end_children`] looks whether the groups it ended are gone.
const POLL: Duration = Duration::from_millis(10);

/// The groups that run, and whether the process is ending.
static LIVE: Mutex<Live> = Mutex::new(Live {
    groups: Vec::new(),
    ending: false,
});

struct Live {
    /// The pid of each child that runs: it leads its group, and is not
    /// reaped yet, so the pid is still the child's.
    groups: Vec<u32>,
    /// [`end_children`] was called: a child started from now on is killed
    /// at once.
    ending: bool,
}

/// The list, held to change it or to signal what is on it (kill(2) does not
/// block). Nothing panics while it is held, so a poisoned one is whole.
fn live() -> MutexGuard<'static, Live> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A child's process group while its call runs: listed for
/// [`end_children`], and killed if the call is dropped before it ends (a Code
/// run that times out drops its calls in flight): `kill_on_drop` alone kills
/// only bash, and `sleep 1000 &` or `npm run dev` would run on.
pub(super) struct Group(Option<u32>);

impl Group {
    /// The group child `pid` leads, listed; killed at once when the process
    /// is ending.
    pub(super) fn enter(pid: u32) -> Self {
        let mut live = live();
        if live.ending {
            signal_group(pid, libc::SIGKILL);
        } else {
            live.groups.push(pid);
        }
        Self(Some(pid))
    }

    /// The call is done with its child: reaped, or killed and left to tokio,
    /// which reaps it. Its pid is no longer the call's to signal.
    pub(super) fn done(&mut self) {
        if let Some(pid) = self.0.take() {
            forget(&mut live(), pid);
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(pid) = self.0.take() {
            let mut live = live();
            signal_group(pid, libc::SIGKILL);
            forget(&mut live, pid);
        }
    }
}

fn forget(live: &mut Live, pid: u32) {
    if let Some(at) = live.groups.iter().position(|p| *p == pid) {
        live.groups.swap_remove(at);
    }
}

/// Ends every child the real workspace runs in this process, for a host
/// about to end without dropping the calls that run them (by a signal it
/// caught, by [`std::process::exit`]): SIGTERM to each one's process group,
/// up to `grace` for them to end, then SIGKILL to what is left. From the
/// call on the process counts as ending: a child the real workspace starts
/// is killed at once, and its call answers as killed (exit `128 + 9`).
///
/// Each child leads a process group of its own, so neither a signal to the
/// host nor the terminal's hangup reaches it: a host that ends with a call
/// still running leaves its command running on, unless it calls this first
/// (a dropped call kills its group: a host whose runtime drops its tasks
/// needs none of this).
///
/// Every child any [`RealWorkspace`](crate::RealWorkspace) starts counts:
/// [`Workspace::shell`] and [`Workspace::run`], a background job on pipes
/// ([`Workspace::shell_streaming`]), a host's own command
/// ([`RealWorkspace::shell_with_stdin`](crate::RealWorkspace::shell_with_stdin)).
/// A detached job ([`Workspace::detach`]) does not: a durable run's job is
/// meant to outlive the process, and its own watchdog ends it once nothing
/// renews its lease.
///
/// Blocks for up to `grace`, and a few milliseconds more: for each child,
/// until the call that runs it has reaped it, so the runtime that runs the
/// calls must run meanwhile (on another thread); else it waits out the
/// grace. `Duration::MAX` waits until every group is gone.
///
/// A child that ends on its own is reaped a moment before it leaves the
/// list, so a call made in that moment signals a pid already freed. macOS
/// and Linux hand pids out in turn, so a freed one is not handed out again
/// until the count has come round.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
///
/// // A host's last step before it ends by the signal it caught.
/// haest_workspace::end_children(Duration::from_millis(500));
/// ```
///
/// [`Workspace::shell`]: haest_core::workspace::Workspace::shell
/// [`Workspace::run`]: haest_core::workspace::Workspace::run
/// [`Workspace::shell_streaming`]: haest_core::workspace::Workspace::shell_streaming
/// [`Workspace::detach`]: haest_core::workspace::Workspace::detach
pub fn end_children(grace: Duration) {
    let deadline = Instant::now().checked_add(grace);
    {
        let mut live = live();
        live.ending = true;
        for &pid in &live.groups {
            signal_group(pid, libc::SIGTERM);
        }
    }
    while !live().groups.is_empty() && deadline.is_none_or(|end| Instant::now() < end) {
        std::thread::sleep(POLL);
    }
    for &pid in &live().groups {
        signal_group(pid, libc::SIGKILL);
    }
}

#[cfg(test)]
mod tests;
