//! The list of the children that run, and its end ([`end_children`]).

use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use super::kill::{rounds, rounds_apart, signal_group, signal_once};

/// How often [`end_children`] looks whether the groups it ended are gone.
const POLL: Duration = Duration::from_millis(10);

/// The children that run, and whether the process is ending.
static LIVE: Mutex<Live> = Mutex::new(Live {
    children: Vec::new(),
    ending: false,
});

struct Live {
    children: Vec<Child>,
    /// [`end_children`] was called: a child started from now on is killed
    /// at once.
    ending: bool,
}

/// A child that runs.
struct Child {
    /// It leads its group, and is not reaped yet, so the pid is still the
    /// child's.
    pid: u32,
    ask: Ask,
}

/// How [`end_children`] asks a child to end, before SIGKILL.
enum Ask {
    /// SIGTERM to its group: a command.
    Term,
    /// Its stdin closed, as MCP's stdio shutdown asks of a server, by this
    /// (taken once [`end_children`] has it); SIGTERM only if it runs on.
    /// Boxed: what holds a server's stdin is haest-mcp's, a type haest-core
    /// cannot name.
    Eof(Option<Box<dyn FnOnce() + Send>>),
}

impl Child {
    /// Asks it to end: SIGTERM to a command's group now, or a server's
    /// stdin closer handed back, to run once the list is let go.
    fn ask_to_end(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        match &mut self.ask {
            Ask::Term => {
                signal_group(self.pid, libc::SIGTERM);
                None
            }
            Ask::Eof(close) => close.take(),
        }
    }
}

/// The list, held to change it or to signal what is on it (one kill(2)
/// each, which does not block; a SIGKILL's later rounds run without it).
/// Nothing panics while it is held, so a poisoned one is whole.
fn live() -> MutexGuard<'static, Live> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A child's process group while it runs: listed for [`end_children`], and
/// killed if dropped before [`done`](Self::done) (a command's call dropped
/// before it ends, a server's connection dropped unclosed): `kill_on_drop`
/// alone kills only the leader, and `sleep 1000 &`, or what a server
/// started, would run on.
#[derive(Debug)]
#[must_use = "dropping it kills the child's group"]
pub struct Group(Option<u32>);

impl Group {
    /// The group the command `pid` leads: [`end_children`] sends it SIGTERM.
    /// Killed at once when the process is ending.
    pub fn enter(pid: u32) -> Self {
        Self::list(pid, Ask::Term)
    }

    /// The group the MCP server `pid` leads, whose stdin `close_stdin`
    /// closes: [`end_children`] closes it first, as MCP's stdio shutdown
    /// asks, and sends SIGTERM only if the server runs on. Killed at once
    /// when the process is ending. `close_stdin` runs at most once, on the
    /// thread that ends the children, with the list let go.
    pub fn enter_server(pid: u32, close_stdin: impl FnOnce() + Send + 'static) -> Self {
        Self::list(pid, Ask::Eof(Some(Box::new(close_stdin))))
    }

    fn list(pid: u32, ask: Ask) -> Self {
        let killed = {
            let mut live = live();
            if live.ending {
                signal_once(pid, libc::SIGKILL)
            } else {
                live.children.push(Child { pid, ask });
                None
            }
        };
        if let Some(pgid) = killed {
            rounds_apart(pgid);
        }
        Self(Some(pid))
    }

    /// The child is reaped, or killed and left to the runtime, which reaps
    /// it: its pid is no longer this group's to signal.
    pub fn done(&mut self) {
        if let Some(pid) = self.0.take() {
            forget(&mut live(), pid);
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(pid) = self.0.take() {
            let killed = {
                let mut live = live();
                let killed = signal_once(pid, libc::SIGKILL);
                forget(&mut live, pid);
                killed
            };
            if let Some(pgid) = killed {
                rounds_apart(pgid);
            }
        }
    }
}

fn forget(live: &mut Live, pid: u32) {
    if let Some(at) = live.children.iter().position(|c| c.pid == pid) {
        live.children.swap_remove(at);
    }
}

/// Ends every child haest runs in this process, for a host about to end
/// without dropping what runs them (by a signal it caught, by
/// [`std::process::exit`]). A command gets SIGTERM to its process group; an
/// MCP server gets its stdin closed, as MCP's stdio shutdown asks, and
/// SIGTERM to its group at half of `grace` if it runs on. Once `grace` is
/// over, SIGKILL to every group left. From the call on the process counts
/// as ending: a child started after it is killed at once (a command's call
/// answers as killed, exit `128 + 9`; a server does not connect).
///
/// Each child leads a process group of its own, so neither a signal to the
/// host nor the terminal's hangup reaches it: a host that ends with one
/// running leaves it running on, unless it calls this first. A dropped call
/// or server connection kills its group, so a host whose runtime drops its
/// tasks needs none of this.
///
/// Every child counts: haest-workspace's `RealWorkspace` commands (`shell`,
/// `run`, a background job on pipes, a host's own `shell_with_stdin`) and
/// every stdio server a haest-mcp `McpHub` connects. A durable run's
/// detached job does not: it is meant to outlive the process, and its own
/// watchdog ends it once nothing renews its lease.
///
/// Blocks for up to `grace`, and a few milliseconds more: for each child,
/// until what runs it has reaped it, so the runtime that runs them must run
/// meanwhile (on another thread); else it waits out the grace.
/// `Duration::MAX` waits until every group is gone; a server that runs on
/// past its stdin's close then never gets SIGTERM. Outside Linux the last
/// SIGKILL is sent again until each group is gone, which adds a second at
/// most, for all of them, when some member does not die.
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
/// haest_core::children::end_children(Duration::from_millis(500));
/// ```
pub fn end_children(grace: Duration) {
    let started = Instant::now();
    let closes: Vec<_> = {
        let mut live = live();
        live.ending = true;
        live.children
            .iter_mut()
            .filter_map(Child::ask_to_end)
            .collect()
    };
    for close in closes {
        close();
    }
    // Every server on the list now had its stdin closed: one listed after
    // the call was killed as it was listed.
    let server = |c: &Child| matches!(c.ask, Ask::Eof(_));
    wait_while(started.checked_add(grace / 2), server);
    for child in live().children.iter().filter(|c| server(c)) {
        signal_group(child.pid, libc::SIGTERM);
    }
    wait_while(started.checked_add(grace), |_| true);
    // One SIGKILL to each group while the list holds its pid; the rounds
    // after it once the list is let go, here: the process is ending, and a
    // thread of their own could die with it.
    let killed = (live().children.iter())
        .filter_map(|c| signal_once(c.pid, libc::SIGKILL))
        .collect();
    rounds(killed);
}

/// Waits while a child on the list is `still`, until `until` (None: for
/// good).
fn wait_while(until: Option<Instant>, still: impl Fn(&Child) -> bool) {
    while live().children.iter().any(&still) && until.is_none_or(|end| Instant::now() < end) {
        std::thread::sleep(POLL);
    }
}
