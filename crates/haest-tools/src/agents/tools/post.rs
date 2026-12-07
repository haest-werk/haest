//! The agent tools that reach an agent already started: SendMessage (which
//! resumes one that stopped at a cap, with resumes on) and StopAgent.

use async_trait::async_trait;
use haest_core::{
    ToolCall,
    run::{RecordError, ToolRecord},
    tool::{JsonMap, ResumeCall, Tool, ToolContext, ToolError, ToolOutput, req_str},
};
use serde_json::{Value, json};

use super::{
    super::{
        AgentDirectoryRef, AgentMessage, AgentRef, AgentToolOptions, Sender, SubagentBudget, budget,
    },
    AGENT_TOOLS,
};

#[derive(Debug)]
pub(super) struct SendMessageTool {
    pub hub: AgentDirectoryRef,
    pub me: AgentRef,
    pub opts: AgentToolOptions,
}

impl SendMessageTool {
    /// The budget for a resume: only one the call names, with resumes and
    /// budgets on, refused when its time does not fit what is left of this
    /// agent's turn. None leaves the new turn the caps: a message to a
    /// running agent is never refused for a budget it does not need.
    fn budget(
        &self,
        input: &JsonMap,
        ctx: &ToolContext,
    ) -> Result<Option<SubagentBudget>, ToolError> {
        let (true, Some(caps)) = (self.opts.resumes, &self.opts.budget_caps) else {
            return Ok(None);
        };
        if input.get("budget").is_none_or(Value::is_null) {
            return Ok(None);
        }
        let (above, left) = (self.opts.budget_above_caps, ctx.turn_time_left());
        budget::of_call(input, caps, above, self.me.depth, left).map(Some)
    }
}

#[async_trait]
impl Tool for SendMessageTool {
    fn name(&self) -> &str {
        AGENT_TOOLS[1]
    }
    fn kind(&self) -> &str {
        "agent.unknown"
    }
    /// A program steers a subagent it started while that one runs: one
    /// hand-over under the hub's lock, waiting on nothing.
    fn runs_together(&self) -> bool {
        true
    }
    fn description(&self) -> String {
        let running = "Send a message to another running agent of this conversation: \"main\" (the conversation's own agent) or a subagent by name. It reads it at its next step.";
        if !self.opts.resumes {
            return running.into();
        }
        format!(
            "{running} A subagent that stopped at a cap, whose result says it can be resumed, goes on with the message as a new turn instead; its answer arrives as a message."
        )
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
        if let (true, Some(caps)) = (self.opts.resumes, &self.opts.budget_caps) {
            params["properties"]["budget"] =
                budget::schema(caps, self.opts.budget_above_caps, true);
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
        };
        let said = self
            .hub
            .deliver(message)
            .map_err(|e| ToolError::Input(e.to_string()))?;
        Ok(ToolOutput::text(said))
    }
}

#[derive(Debug)]
pub(super) struct StopAgentTool {
    pub hub: AgentDirectoryRef,
}

#[async_trait]
impl Tool for StopAgentTool {
    fn name(&self) -> &str {
        AGENT_TOOLS[2]
    }
    fn kind(&self) -> &str {
        "agent.unknown"
    }
    /// A program stops a subagent it started while that one runs: one
    /// change under the hub's lock, waiting on nothing.
    fn runs_together(&self) -> bool {
        true
    }
    fn description(&self) -> String {
        "Stop a running subagent by name. A stopped foreground agent returns what it had so far."
            .into()
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {"name": {"type": "string"}},
            "required": ["name"]
        })
    }
    /// A call that may have run before a stop runs again on resume:
    /// stopping twice is harmless, and a member already gone is "not
    /// running".
    fn on_resume_call(&self, _: &ToolCall, _: &[ToolRecord]) -> Result<ResumeCall, RecordError> {
        Ok(ResumeCall::Rerun)
    }
    async fn execute(&self, input: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let name = req_str(&input, "name")?;
        Ok(ToolOutput::text(if self.hub.stop(name) {
            format!("Stopped \"{name}\".")
        } else {
            format!("\"{name}\" is not running.")
        }))
    }
}
