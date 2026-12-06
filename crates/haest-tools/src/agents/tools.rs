//! The agent tools. Each agent gets its own copies, bound to its name -- that is
//! the `from` on every message it sends.

use async_trait::async_trait;
use haest_core::{
    __private::{VALUE_DEPTH, VALUE_VISITS},
    ToolCall,
    run::{RecordError, ToolRecord},
    tool::{
        JsonMap, ResumeCall, Tool, ToolContext, ToolError, ToolOutput, opt_bool, opt_str, req_str,
    },
};
use serde_json::{Value, json};

use super::{
    AgentDirectoryRef, AgentError, AgentMessage, AgentRef, AgentToolOptions, Ending, Sender,
    SpawnInput, SubagentBudget, budget, schema::NOT_IN_BACKGROUND,
};
use haest_core::Tools;

/// The names of the agent tools ([`agent_tools`]), in their order: a host
/// that builds a list around them (a Code tool that may call them) finds
/// them by these.
pub const AGENT_TOOLS: [&str; 3] = ["Agent", "SendMessage", "StopAgent"];

#[derive(Debug)]
struct AgentTool {
    hub: AgentDirectoryRef,
    me: AgentRef,
    opts: AgentToolOptions,
}

impl AgentTool {
    /// The named kind, else the host's default; None when the host has no kinds.
    fn subagent_type(&self, input: &JsonMap) -> Result<Option<String>, ToolError> {
        let Some(types) = &self.opts.types else {
            return Ok(None);
        };
        let kind = opt_str(input, "subagent_type")?.unwrap_or(types.default_kind());
        if !types.names().iter().any(|n| n == kind) {
            return Err(ToolError::Input(format!(
                "subagent_type \"{kind}\" is not one of: {}",
                types.names().join(", ")
            )));
        }
        Ok(Some(kind.to_string()))
    }

    /// The call's budget within the caps, when budgets are on; refused when
    /// its time does not fit what is left of this agent's turn. A member
    /// that ran before a stop goes on: its time was fitted when it started,
    /// and its turn's caps go on counting from there.
    fn budget(
        &self,
        input: &JsonMap,
        ctx: &ToolContext,
    ) -> Result<Option<SubagentBudget>, ToolError> {
        let Some(caps) = &self.opts.budget_caps else {
            return Ok(None);
        };
        let asked = budget::requested(input, caps)?;
        // Main's turn is capped by max_turn_minutes, a subagent's by its own time.
        let setting = if self.me.depth == 0 {
            "max_turn_minutes"
        } else {
            "subagent_minutes"
        };
        if ctx.resumed_records().is_empty() {
            budget::fit_time(&asked, ctx.turn_time_left(), setting)
                .map_err(|e| ToolError::Input(e.to_string()))?;
        }
        Ok(Some(asked))
    }
}

#[async_trait]
impl Tool for AgentTool {
    fn name(&self) -> &str {
        AGENT_TOOLS[0]
    }
    fn kind(&self) -> &str {
        "task.spawn"
    }
    /// A program's calls run side by side: each is a subagent's own turn,
    /// held to the hub's caps (one over its count is refused, not queued).
    /// They share the workspace: two that edit the same file race.
    fn runs_together(&self) -> bool {
        true
    }
    fn description(&self) -> String {
        "Start a subagent: a separate agent with its own context that does one self-contained task and returns its final answer to you. Use it to keep a big search or a side task out of your own context, or (run_in_background) to work in parallel -- its answer then arrives as a message. Give it a complete brief: it sees nothing of this conversation.".into()
    }
    fn parameters(&self) -> Value {
        let model = self
            .opts
            .model_description
            .as_deref()
            .unwrap_or("provider:model to run it on (optional; defaults to yours)");
        let mut params = json!({
            "type": "object",
            "properties": {
                "description": {"type": "string", "description": "Short (3-5 words) label for the task"},
                "prompt": {"type": "string", "description": "The complete brief: goal, what you know, what to return"},
                "name": {"type": "string", "description": "Address for SendMessage (optional; derived from description)"},
                "model": {"type": "string", "description": model},
                "run_in_background": {"type": "boolean", "description": "Return at once; the answer arrives as a message"}
            },
            "required": ["description", "prompt"]
        });
        if let Some(types) = &self.opts.types {
            params["properties"]["subagent_type"] = json!({
                "type": "string",
                "enum": types.names(),
                "description": types.description()
            });
        }
        if let Some(caps) = &self.opts.budget_caps {
            params["properties"]["budget"] = budget::schema(caps);
        }
        params
    }
    /// The model's description, after a first sentence that says how many
    /// run at once and what a call resolves to: a program's line shows only
    /// that sentence.
    fn program_description(&self) -> String {
        let at_once = match self.opts.max_concurrent {
            Some(n) => format!(", at most {n} at once"),
            None => String::new(),
        };
        format!(
            "Run a subagent on one task{at_once}; resolves to its text, or with `schema` the JSON value matching it. {}",
            self.description()
        )
    }
    /// The model's parameters, and `schema`: a program's alone.
    fn program_parameters(&self) -> Value {
        let mut params = self.parameters();
        let (again, fails) = match self.opts.schema_retries {
            0 => (String::new(), "one that does not match"),
            1 => (
                " (told what is wrong and asked again once when it does not)".to_string(),
                "one that never matches",
            ),
            n => (
                format!(
                    " (told what is wrong and asked again, at most {n} times, when it does not)"
                ),
                "one that never matches",
            ),
        };
        params["properties"]["schema"] = json!({
            "type": "object",
            "description": format!("A JSON Schema for the answer: the subagent ends with one JSON value that matches it{again}, and the call resolves to that value; {fails} throws, saying why. Foreground only. A very large or deeply nested answer is checked up to its first {VALUE_VISITS} schemas, {VALUE_DEPTH} deep; the rest passes")
        });
        params
    }
    /// Its text, or, with `schema`, the value: what a program's call resolves to.
    fn output_schema(&self) -> Option<Value> {
        Some(json!({
            "anyOf": [
                {"type": "string", "description": "Its final answer"},
                {"description": "With `schema`: its answer, the JSON value that matches it"}
            ]
        }))
    }
    /// A call that started a member in a durable run goes on with it
    /// ([`AgentDirectory::spawn_in`](super::AgentDirectory::spawn_in)); one
    /// that recorded nothing is reported as interrupted, as before.
    fn on_resume_call(
        &self,
        _call: &ToolCall,
        records: &[ToolRecord],
    ) -> Result<ResumeCall, RecordError> {
        super::hub::on_resume(records)
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        // A member that ran before a stop goes on: no new work starts.
        if ctx.resumed_records().is_empty() {
            refuse_while_winding_down(ctx)?;
        }
        let background = opt_bool(&input, "run_in_background")?;
        let schema = answer_schema(&input, ctx, background)?;
        let typed = schema.is_some();
        let spawn = SpawnInput {
            description: req_str(&input, "description")?.into(),
            prompt: req_str(&input, "prompt")?.into(),
            name: opt_str(&input, "name")?.map(Into::into),
            model_spec: opt_str(&input, "model")?.map(Into::into),
            background,
            subagent_type: self.subagent_type(&input)?,
            budget: self.budget(&input, ctx)?,
            schema,
        };
        let out = self
            .hub
            .spawn_in(&self.me, spawn, ctx)
            .await
            .map_err(|e| ToolError::Input(e.to_string()))?;
        let base = ToolOutput {
            child_cost_usd: Some(out.cost_usd),
            open_if_suspended: out.resumable,
            ..Default::default()
        };
        Ok(match (typed, out.value) {
            (false, _) => ToolOutput {
                content: out.text,
                is_error: matches!(
                    out.ending,
                    Ending::Capped(_) | Ending::Failed(_) | Ending::Crashed(_)
                ),
                ..base
            },
            (true, Some(value)) => ToolOutput {
                content: value.to_string(),
                structured: Some(value),
                ..base
            },
            // The text says why: a mismatch, or the subagent never answered.
            (true, None) => ToolOutput {
                content: out.text,
                is_error: true,
                ..base
            },
        })
    }
}

/// The call's `schema`: a program's only (a model's own call reads as it
/// always did, a `schema` in it unread), in the foreground, and a JSON
/// Schema object. Its types are the hub's to check, whoever spawns.
fn answer_schema(
    input: &JsonMap,
    ctx: &ToolContext,
    background: bool,
) -> Result<Option<Value>, ToolError> {
    let schema = match input.get("schema") {
        Some(Value::Null) | None => return Ok(None),
        Some(_) if !ctx.is_program() => return Ok(None),
        Some(schema) => schema,
    };
    if !schema.is_object() {
        return Err(ToolError::Input(
            "schema is a JSON Schema: an object, e.g. {type: 'object', properties: {...}}".into(),
        ));
    }
    if background {
        return Err(ToolError::Input(NOT_IN_BACKGROUND.into()));
    }
    Ok(Some(schema.clone()))
}

/// No new subagent while the caller's turn winds down
/// ([`ToolContext::wind_down`]): the refusal says why.
fn refuse_while_winding_down(ctx: &ToolContext) -> Result<(), ToolError> {
    match ctx.wind_down().check() {
        Some(w) => Err(ToolError::Input(AgentError::WindingDown(w).to_string())),
        None => Ok(()),
    }
}

#[derive(Debug)]
struct SendMessageTool {
    hub: AgentDirectoryRef,
    me: AgentRef,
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
        "Send a message to another running agent of this conversation: \"main\" (the conversation's own agent) or a subagent by name. It reads it at its next step.".into()
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "to": {"type": "string", "description": "\"main\" or an agent name"},
                "message": {"type": "string"}
            },
            "required": ["to", "message"]
        })
    }
    async fn execute(&self, input: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let to = req_str(&input, "to")?;
        if to == self.me.name {
            return Err(ToolError::Input("that is you".into()));
        }
        let message = AgentMessage::new(
            Sender::Agent(self.me.name.clone()),
            to,
            req_str(&input, "message")?,
        );
        let said = self
            .hub
            .deliver(message)
            .map_err(|e| ToolError::Input(e.to_string()))?;
        Ok(ToolOutput::text(said))
    }
}

#[derive(Debug)]
struct StopAgentTool {
    hub: AgentDirectoryRef,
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

/// The agent tools `me` gets, over `hub` (the directory itself, or an `Arc`
/// of one the host keeps too): Agent only when it may still spawn
/// ([`AgentToolOptions::with_can_spawn`]), SendMessage and StopAgent always. Each
/// is bound to `me`: it is the `from` of every spawn and message. `opts` adds
/// the host's kinds of subagent, its `model` text and budgets.
///
/// [`SubagentHub::tools_for`](super::SubagentHub::tools_for) builds these
/// over the hub, working out `can_spawn` from its caps.
/// [`AgentDirectory`](super::AgentDirectory) has an example.
pub fn agent_tools(
    hub: impl Into<AgentDirectoryRef>,
    me: AgentRef,
    opts: AgentToolOptions,
) -> Tools {
    let hub = hub.into();
    let mut tools = Tools::new();
    if opts.can_spawn {
        tools.push(AgentTool {
            hub: hub.clone(),
            me: me.clone(),
            opts,
        });
    }
    tools.push(SendMessageTool {
        hub: hub.clone(),
        me,
    });
    tools.push(StopAgentTool { hub });
    tools
}
