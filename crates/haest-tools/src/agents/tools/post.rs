//! The agent tools that reach an agent already started: SendMessage (which
//! resumes one that ended, with resuming on) and TaskStop.

use async_trait::async_trait;
use haest_core::{
    ToolCall,
    run::{RecordError, ToolRecord},
    tool::{
        JsonMap, ResumeCall, Tool, ToolContext, ToolError, ToolOutput, opt_bool, opt_str, req_str,
    },
};
use serde_json::{Value, json};

use super::{
    super::{
        AgentDirectoryRef, AgentMessage, AgentRef, AgentToolOptions, Sender, SubagentBudget,
        budget::{self, Param, TurnLeft},
        run::idle_said,
    },
    AGENT_TOOLS,
};
use crate::jobs::JobHub;

#[derive(Debug)]
pub(super) struct SendMessageTool {
    pub hub: AgentDirectoryRef,
    pub me: AgentRef,
    pub opts: AgentToolOptions,
}

impl SendMessageTool {
    /// The budget for a resume: only one the call names, with resuming and
    /// budgets on, refused when its time does not fit what is left of this
    /// agent's turn. None leaves the new turn the caps: a message to a
    /// running agent is never refused for a budget it does not need.
    fn budget(
        &self,
        input: &JsonMap,
        ctx: &ToolContext,
    ) -> Result<Option<SubagentBudget>, ToolError> {
        let Some(caps) = self.opts.reopen_budget_caps() else {
            return Ok(None);
        };
        if input.get("budget").is_none_or(Value::is_null) {
            return Ok(None);
        }
        let left = TurnLeft::of(&self.me, ctx);
        budget::of_call(input, caps, self.opts.budget_reach, left).map(Some)
    }
}

impl SendMessageTool {
    /// Whether the hub asks a message to a subagent idle for long to say
    /// `wake_up` (T148): resuming is on, and the check is
    /// ([`WakeAfter::checks`](haest_core::caps::WakeAfter::checks)).
    /// A host's own directory (no caps) says nothing against it.
    fn takes_wake_up(&self) -> bool {
        self.opts.reopen && self.opts.caps.is_none_or(|c| c.wake_after.checks())
    }

    /// What the description says of `wake_up`: after how long it is needed.
    fn wake_up_said(&self) -> String {
        let idle = (self.opts.caps.and_then(|c| idle_said(c.wake_after)))
            .unwrap_or_else(|| "for a while".to_string());
        format!(
            " A subagent that has been idle {idle} has a cold prompt cache, and resuming it reads its whole history again at full price: a message to it is refused unless you set `wake_up` to true."
        )
    }
}

#[async_trait]
impl Tool for SendMessageTool {
    fn name(&self) -> &str {
        AGENT_TOOLS[1]
    }
    fn kind(&self) -> &str {
        "agent.message"
    }
    /// A program steers a subagent it started while that one runs: one
    /// hand-over under the hub's lock, waiting on nothing.
    fn runs_together(&self) -> bool {
        true
    }
    fn description(&self) -> String {
        let running = "Send a message to another running agent of this conversation: \"main\" (the conversation's own agent) or a subagent by name. It reads it at its next step.";
        if !self.opts.reopen {
            return running.into();
        }
        let wake = if self.takes_wake_up() {
            self.wake_up_said()
        } else {
            String::new()
        };
        format!(
            "{running} A subagent that has ended, however it ended, is resumed instead: the message is its next turn, on its whole history (its context intact), and its answer arrives as a message.{wake}"
        )
    }
    fn prompt_guide(&self) -> Option<String> {
        Some(if self.takes_wake_up() {
            "Use SendMessage to steer a running subagent, to continue one that has ended with its context intact (set `wake_up` to true when it has been idle for long), or to tell main something, by name."
        } else if self.opts.reopen {
            "Use SendMessage to steer a running subagent, to continue one that has ended with its context intact, or to tell main something, by name."
        } else {
            "Use SendMessage to steer a running subagent, or to tell main something, by name."
        }
        .into())
    }
    fn parameters(&self) -> Value {
        let mut params = json!({
            "type": "object",
            "properties": {
                "to": {"type": "string", "description": "\"main\" or an agent name"},
                "message": {"type": "string"}
            },
            "required": ["to", "message"]
        });
        if self.takes_wake_up() {
            params["properties"]["wake_up"] = json!({
                "type": "boolean",
                "description": "Set true to resume a subagent whose prompt cache has gone cold (it has been idle for long): the resume reads its whole history again at full price. Without it, a message to such a subagent is refused. Not needed for a running or a recently ended one."
            });
        }
        if let Some(caps) = self.opts.reopen_budget_caps() {
            params["properties"]["budget"] =
                budget::schema(caps, self.opts.budget_reach, Param::Reopen);
        }
        params
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let to = req_str(&input, "to")?;
        if to == self.me.name {
            return Err(ToolError::Input("that is you".into()));
        }
        let message = AgentMessage::new(
            Sender::Agent(self.me.name.clone()),
            to,
            req_str(&input, "message")?,
        );
        let message = match self.budget(&input, ctx)? {
            Some(budget) => message.with_budget(budget),
            None => message,
        }
        .with_wake_up(opt_bool(&input, "wake_up")?);
        let said = self
            .hub
            .deliver(message)
            .map_err(|e| ToolError::Input(e.to_string()))?;
        Ok(ToolOutput::text(said))
    }
}

/// TaskStop: Claude Code's one stop tool (T94 S4). `task_id` names a
/// subagent or a background job; `shell_id` is the deprecated spelling of
/// a job's id for calls written against KillShell. Neither name is
/// required by the schema (Claude Code's shape); the call itself refuses
/// a missing id, naming both spellings. Either side may be absent (a
/// builtin-only host wires jobs alone; the agent hub wires both) -- see
/// [`task_stop_tool`](super::task_stop_tool). A subagent's name wins
/// over a job id of the same name.
#[derive(Debug)]
pub(super) struct TaskStopTool {
    pub hub: Option<AgentDirectoryRef>,
    pub jobs: Option<JobHub>,
}

#[async_trait]
impl Tool for TaskStopTool {
    fn name(&self) -> &str {
        AGENT_TOOLS[2]
    }
    fn kind(&self) -> &str {
        "task.stop"
    }
    /// A program stops a subagent it started while that one runs: one
    /// change under the hub's lock, waiting on nothing.
    fn runs_together(&self) -> bool {
        true
    }
    fn canonical_input(&self, input: &JsonMap) -> JsonMap {
        let mut out = JsonMap::new();
        if let Some(id) = input.get("task_id").or_else(|| input.get("shell_id")) {
            out.insert("task_id".into(), id.clone());
        }
        out
    }
    /// With jobs alone (a host with subagents off, T169) it names no
    /// subagent: there is none to stop.
    fn description(&self) -> String {
        match self.hub {
            Some(_) => "Stop a running subagent by name, or a background job by id. A stopped foreground agent returns what it had so far.",
            None => "Stop a running background job by its id.",
        }
        .into()
    }
    fn prompt_guide(&self) -> Option<String> {
        let guide = match self.hub {
            Some(_) => {
                "Use TaskStop to stop a subagent or a background job you no longer need, by its name or id."
            }
            None => "Use TaskStop to stop a background job you no longer need, by its id.",
        };
        Some(guide.into())
    }
    fn parameters(&self) -> Value {
        let task_id = match self.hub {
            Some(_) => {
                "What to stop: a subagent's name or a background job's id (a subagent's name wins over a job id of the same name; a Monitor id prints as its job id)"
            }
            None => "The background job to stop, by its id (a Monitor id prints as its job id)",
        };
        json!({
            "type": "object",
            "properties": {
                "task_id": {"type": "string", "description": task_id},
                "shell_id": {"type": "string", "description": "Deprecated: a background job's id. task_id is preferred"}
            }
        })
    }
    /// A call that may have run before a stop runs again on resume:
    /// stopping twice is harmless, and a member already gone is "not
    /// running".
    fn on_resume_call(&self, _: &ToolCall, _: &[ToolRecord]) -> Result<ResumeCall, RecordError> {
        Ok(ResumeCall::Rerun)
    }
    async fn execute(&self, input: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        // task_id first, and only an absent or empty one falls back to
        // shell_id (an empty task_id with a real shell_id stops the job).
        let named = opt_str(&input, "task_id")?.filter(|id| !id.is_empty());
        let id = match named {
            Some(id) => id,
            None => opt_str(&input, "shell_id")?
                .filter(|id| !id.is_empty())
                .ok_or_else(|| {
                    ToolError::Input(
                        "TaskStop needs task_id (a subagent's name or a background job's id); shell_id is the deprecated spelling of a job's id"
                            .into(),
                    )
                })?,
        };
        if self.hub.as_ref().is_some_and(|hub| hub.stop(id)) {
            return Ok(ToolOutput::text(format!("Stopped subagent \"{id}\".")));
        }
        match &self.jobs {
            None => Ok(ToolOutput::text(format!("\"{id}\" is not running."))),
            Some(jobs) => match jobs.get(id) {
                Some(job) => Ok(ToolOutput::text(if jobs.kill(id) {
                    format!("Killed job {id} ({}).", job.command)
                } else {
                    format!("Job {id} already {}.", job.state())
                })),
                None => {
                    let running: Vec<String> = jobs.running().into_iter().map(|j| j.id).collect();
                    Err(ToolError::Input(format!(
                        "no subagent or background job \"{id}\"; running jobs: {}",
                        if running.is_empty() {
                            "none".to_string()
                        } else {
                            running.join(", ")
                        }
                    )))
                }
            },
        }
    }
}
