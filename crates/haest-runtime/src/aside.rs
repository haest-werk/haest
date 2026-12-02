//! The runtime's [`Aside`]: its subagents and its background jobs, for a
//! peer to stop or write to while a turn runs.

use haest_core::error::BoxError;
use haest_session::Aside;
use haest_tools::{AgentDirectory, AgentMessage, JobHub, MAIN_AGENT, Sender, SubagentHub};

/// Who a person's message to a subagent says it is from, when the peer
/// names nobody.
const PERSON: &str = "Operator";

/// Main's subagents and jobs: cheap handles onto the runtime's own.
pub(crate) struct RuntimeAside {
    pub(crate) subagents: SubagentHub,
    pub(crate) jobs: Option<JobHub>,
}

impl Aside for RuntimeAside {
    fn stop_agent(&self, name: &str) -> Result<(), BoxError> {
        if self.subagents.stop(name) {
            Ok(())
        } else {
            Err(not_running(&self.subagents, name).into())
        }
    }

    fn message_agent(&self, name: &str, text: &str, from: Option<&str>) -> Result<(), BoxError> {
        if name == MAIN_AGENT {
            return Err("main reads a person's input as a turn: send one".into());
        }
        let from = Sender::Person(from.unwrap_or(PERSON).to_string());
        let message = AgentMessage::new(from, name, text);
        self.subagents
            .deliver(message)
            .map(drop)
            .map_err(Into::into)
    }

    fn stop_job(&self, id: &str) -> Result<(), BoxError> {
        let Some(jobs) = &self.jobs else {
            return Err("this conversation runs no background jobs".into());
        };
        if jobs.kill(id) {
            Ok(())
        } else {
            Err(format!("no background job \"{id}\" is running").into())
        }
    }
}

/// Why `name` could not be stopped, with who could be.
fn not_running(hub: &SubagentHub, name: &str) -> String {
    let running = hub.running();
    if running.is_empty() {
        format!("no subagent \"{name}\" is running; none is")
    } else {
        format!(
            "no subagent \"{name}\" is running; running: {}",
            running.join(", ")
        )
    }
}
