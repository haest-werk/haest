//! [`Aside`]: what a peer may do to a conversation's background work at any
//! moment, a turn running or not.

use haest_core::error::BoxError;
use haest_wire::Origin;

/// PLUG POINT: a conversation's background work, reachable while a turn
/// runs: its subagents and its jobs. [`Driven::aside`](crate::Driven::aside)
/// hands one to [`start`](crate::start), and the session's
/// [`control`](crate::SessionHandle::control) serves
/// [`Control::StopAgent`](crate::Control::StopAgent),
/// [`Control::MessageAgent`](crate::Control::MessageAgent) and
/// [`Control::StopJob`](crate::Control::StopJob) through it at once, never
/// waiting for the turn: a subagent the turn waits on is exactly the one a
/// person wants to stop.
///
/// Every method has a default that refuses, so a host serves what it has.
/// Each is called on the caller's task and must not block.
pub trait Aside: Send + Sync {
    /// Stop the running subagent `name`, as its StopAgent tool would.
    ///
    /// # Errors
    ///
    /// When no subagent by that name runs; nothing changes then.
    fn stop_agent(&self, name: &str) -> Result<(), BoxError> {
        Err(format!("no subagent \"{name}\" runs here").into())
    }

    /// Hand `text` to the running subagent `name` as `origin`'s (`from`:
    /// the name the host shows for its writer, None for its default): it
    /// reads it at its next step, a person's as the person's and an agent's
    /// as an agent's.
    ///
    /// # Errors
    ///
    /// When it cannot be reached (it finished, or never ran here).
    fn message_agent(
        &self,
        name: &str,
        text: &str,
        from: Option<&str>,
        origin: Origin,
    ) -> Result<(), BoxError> {
        let _ = (text, from, origin);
        Err(format!("no subagent \"{name}\" runs here").into())
    }

    /// Stop the background job `id`, as KillShell would.
    ///
    /// # Errors
    ///
    /// When no job by that id runs; nothing changes then.
    fn stop_job(&self, id: &str) -> Result<(), BoxError> {
        Err(format!("no background job \"{id}\" runs here").into())
    }
}

haest_core::plug_ref! {
    /// An [`Aside`], shared: what [`Driven::aside`](crate::Driven::aside)
    /// returns.
    pub struct AsideRef(dyn Aside);
}
