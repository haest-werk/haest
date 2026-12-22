//! `AutomationCreate`, `AutomationUpdate`, `AutomationList` and
//! `AutomationGet`, shaped like the `Task*` tools the models know. Main's
//! alone, beside the Cron tools: a subagent's run is one turn, which nothing
//! wakes again.

use std::collections::BTreeSet;

use async_trait::async_trait;
use haest_automations::Rule;
use haest_core::{
    Tools,
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput, opt_bool, req_str},
};
use haest_mods::{ModToolCall, Mods};
use serde_json::{Value, json};

use super::{Automations, LIFE_DAYS, MAX_RULES, command, shell, steps, text};
use crate::loops::LoopHub;

/// The most of a log the model reads.
const LOG_LINES: usize = 30;

/// Who says whether a rule may have the commands it names.
#[derive(Clone)]
pub(crate) struct Guard {
    pub(crate) mods: Mods,
    /// The host ends once nothing is left to do (`-p`).
    pub(crate) settles_when_idle: bool,
}

/// The tools over the conversation's `automations`; a list names its
/// `loops` too.
pub(crate) fn automation_tools(
    automations: &Automations,
    loops: Option<&LoopHub>,
    guard: Guard,
) -> Tools {
    Tools::new()
        .with(Create {
            automations: automations.clone(),
            guard,
        })
        .with(Update(automations.clone()))
        .with(List(automations.clone(), loops.cloned()))
        .with(Get(automations.clone()))
}

impl Guard {
    /// Every command `rule` names is judged now, while the human is there
    /// to ask, as the Bash call it amounts to ([`shell::judged`]): by the
    /// approvals, by auto mode and by the user's own hooks. `before`, the
    /// rule it replaces, had its own judged.
    async fn judge(
        &self,
        rule: &Rule,
        before: Option<&Rule>,
        ctx: &ToolContext,
    ) -> Result<(), ToolError> {
        let known = before.into_iter().flat_map(Rule::commands);
        let mut known: BTreeSet<_> = known.map(|command| shell::judged(&command)).collect();
        for command in rule.commands().map(|command| shell::judged(&command)) {
            if !known.insert(command.clone()) {
                continue;
            }
            let about = format!("Automation {}", rule.name());
            let input = json!({ "command": command, "description": about });
            let call = ModToolCall {
                name: "Bash".into(),
                input: input.as_object().cloned().unwrap_or_default(),
                read_only: false,
            };
            let judged = self.mods.before(call, ctx).await?;
            match judged.input.get("command").and_then(Value::as_str) {
                Some(same) if same == command => {}
                other => {
                    return Err(ToolError::Input(format!(
                        "a hook changes the command `{command}` to `{}`: make the rule with that one",
                        other.unwrap_or_default()
                    )));
                }
            }
        }
        let known: Vec<_> = before.into_iter().flat_map(steps::programs).collect();
        for code in steps::programs(rule).filter(|code| !known.contains(code)) {
            let call = ModToolCall {
                name: haest_code::CODE_TOOL_NAME.into(),
                input: steps::code_input(rule.name(), code),
                read_only: false,
            };
            let judged = self.mods.before(call, ctx).await?;
            if judged.input.get("code").and_then(Value::as_str) != Some(code) {
                return Err(ToolError::Input(
                    "a hook changes the program of a `code` step: make the rule with that one"
                        .into(),
                ));
            }
        }
        Ok(())
    }
}

/// The `AutomationCreate` tool.
struct Create {
    automations: Automations,
    guard: Guard,
}

#[async_trait]
impl Tool for Create {
    fn name(&self) -> &str {
        "AutomationCreate"
    }

    fn kind(&self) -> &str {
        "agent.automation"
    }

    fn description(&self) -> String {
        format!(
            "Arm an automation: a rule that waits for something, checks whether it matters, and then runs steps. Waiting costs no turn. Use it when the user wants something done WHEN something else happens (\"tell me when CI goes red\", \"look at each new issue\", \"run the tests every night and only bother me if they fail\"), and wherever you would otherwise check the same thing again and again.

Pick the simplest tool that does it: a prompt at a time, nothing to check first: CronCreate. The output of one command over the next minutes: Monitor. One thing you wait for now: one foreground Bash call. Anything with a condition, steps that run without you, or a watch over hours or days: this.

The fields are a GitHub Actions workflow's, with `steps` at the top. Load the `automations` skill, where you have it, before you write one: it has every trigger and key. In short:

{{\"name\": \"red-ci\", \"description\": \"PR 412 goes in today\", \"on\": {{\"poll\": {{\"run\": \"gh pr checks 412 --json name,bucket\", \"every\": \"1m\"}}, \"cooldown\": \"15m\"}}, \"if\": \"event.json.exists(c, c.bucket == 'fail')\", \"steps\": [{{\"uses\": \"prompt\", \"with\": {{\"prompt\": \"CI is red on PR 412. Read the failing job and fix it.\"}}}}]}}

- `on`: `poll` (a command, every so often), `command` (each line of one that keeps running), `file` (files that change), `process` (the end of a pid), `socket`, `job`, `schedule`, `repository_dispatch`, `workflow_dispatch`, `workflow_run`, `session` (this conversation: a turn's end, a tool call), `quiet`.
- `if`: CEL over `event`. A poll fires when it STARTS to hold, not each time it still does.
- `steps`: `run` (a command; what it prints is there for later steps), `uses: prompt` (wakes you with a prompt: a whole turn, so let `if` and `run` do the checking), `uses: agent` (a subagent does it, without your context; read-only unless `permissions: write`), `uses: judge` (a cheap yes or no), `uses: code`, `uses: notify` (a line to the user, no turn).
- `${{{{ }}}}` only as a whole value of `env` or `with`, never inside a command.

With `dry_run: true` the rule is checked, its poll runs once, and you are told whether it would fire; nothing is armed. The commands are approved now, as Bash commands are, and run later without asking. A rule lives {LIFE_DAYS} days unless `stop-after` says otherwise; one with the name of another takes its place; a conversation holds {MAX_RULES} at most."
        )
    }

    fn prompt_guide(&self) -> Option<String> {
        Some("Use AutomationCreate to have something done when something else happens (a check goes red, a new item appears, a line is printed), with the check made by a command and not by you; AutomationGet says why a rule did or did not fire.".into())
    }

    fn parameters(&self) -> Value {
        let map = |about: &str| json!({ "type": "object", "description": about });
        json!({
            "type": "object",
            "properties": {
                "name": {"type": "string", "description": "Letters, digits, - and _: what it is called from now on."},
                "description": {"type": "string", "description": "What it is for, in a sentence. You read it each time it wakes you, when this conversation may be long forgotten."},
                "on": map("What wakes it: one or more triggers, and `cooldown`, `settle`, `stop-after`."),
                "if": {"type": ["string", "array"], "items": {"type": "string"}, "description": "A CEL condition, or a list that must all hold."},
                "steps": {"type": "array", "items": {"type": "object"}, "description": "What it does, in order: each has `run`, or `uses` and `with`."},
                "env": map("Environment of every `run` step."),
                "defaults": map("`run`: the `shell` and `working-directory` of every command."),
                "concurrency": map("`group`, `cancel-in-progress`, `queue`: what happens when runs meet."),
                "max-per-hour": {"type": "integer", "description": "How often it may run in an hour (12 with a `prompt`, `agent` or `judge` step, else 60)."},
                "max-chain": {"type": "integer", "description": "How often it may be woken by what its own run caused (1)."},
                "hold": {"type": "boolean", "description": "Only for a host that ends when your turn does (haest -p): true keeps it going for as long as this rule is armed."},
                "dry_run": {"type": "boolean", "description": "Check it and run its poll once; arm nothing."}
            },
            "required": ["name", "on", "steps"],
            "additionalProperties": false
        })
    }

    /// It changes what wakes the conversation: never beside another call.
    fn read_only(&self) -> bool {
        false
    }

    async fn execute(
        &self,
        mut input: JsonMap,
        ctx: &ToolContext,
    ) -> Result<ToolOutput, ToolError> {
        let automations = &self.automations;
        let dry = opt_bool(&input, "dry_run")?;
        input.remove("dry_run");
        let rule = (automations.read(&Value::Object(input))).map_err(|e| {
            ToolError::Input(format!("the rule is wrong, and nothing was armed:\n{e}"))
        })?;
        let name = rule.name().to_string();
        let before = automations.get(&name).map(|(rule, _)| rule);
        if rule.commands().next().is_some() {
            let may = automations.runner.program().may_run();
            may.map_err(|why| ToolError::Input(why.into()))?;
        }
        self.guard.judge(&rule, before.as_ref(), ctx).await?;
        if dry {
            let said = automations.try_out(rule).await.join("\n");
            return Ok(ToolOutput::text(format!(
                "Tried out, nothing is armed.\n{said}"
            )));
        }
        let holds = rule.holds();
        if automations.add(rule).is_err() {
            return Ok(ToolOutput::error(format!(
                "No room for another automation: {MAX_RULES} are armed already. AutomationUpdate with status \"deleted\" ends one."
            )));
        }
        let done = if before.is_some() {
            "takes the place of the one before"
        } else {
            "is armed"
        };
        let kept = if automations.runner.program().durable() {
            "Kept in the session file: a resume of this session brings it back."
        } else {
            "It lives in this process only and ends with it."
        };
        let ends = if self.guard.settles_when_idle && !holds {
            " NOTE: this haest ends when your turn does, and the rule with it. `hold: true` keeps it going for the rule."
        } else {
            ""
        };
        Ok(ToolOutput::text(format!(
            "Automation {name} {done}. {kept}{ends} The user sees it with /automations; AutomationUpdate with status \"deleted\" ends it."
        )))
    }
}

/// The `AutomationUpdate` tool.
struct Update(Automations);

#[async_trait]
impl Tool for Update {
    fn name(&self) -> &str {
        "AutomationUpdate"
    }

    fn kind(&self) -> &str {
        "agent.automation"
    }

    fn description(&self) -> String {
        "Pause an automation, go on with it, or end it. End one once its job is done for good, or when the user asks. To change what it does, call AutomationCreate with the same name.".into()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": {"type": "string", "description": "The automation."},
                "status": {"type": "string", "enum": ["active", "paused", "deleted"], "description": "paused: it hears nothing until it is active again. deleted: it is gone, and its run is stopped."}
            },
            "required": ["name", "status"],
            "additionalProperties": false
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, input: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let name = req_str(&input, "name")?.trim();
        let (there, now) = match req_str(&input, "status")? {
            "active" => (self.0.pause(name, false), "is active"),
            "paused" => (self.0.pause(name, true), "is paused"),
            "deleted" => (self.0.remove(name), "is gone"),
            other => {
                return Err(ToolError::Input(format!(
                    "`status` is active, paused or deleted, not {other}"
                )));
            }
        };
        Ok(if there {
            ToolOutput::text(format!("Automation {name} {now}."))
        } else {
            let all = command::listed(&self.0);
            ToolOutput::error(format!("No automation {name}. {all}"))
        })
    }
}

/// The `AutomationList` tool.
struct List(Automations, Option<LoopHub>);

#[async_trait]
impl Tool for List {
    fn name(&self) -> &str {
        "AutomationList"
    }

    fn kind(&self) -> &str {
        "agent.automation"
    }

    fn description(&self) -> String {
        "List what is armed to run in this conversation: every automation and where it stands, and the loops and cron jobs beside them.".into()
    }

    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {}, "additionalProperties": false})
    }

    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let mut said = command::listed(&self.0);
        if let Some(loops) = self.1.as_ref().filter(|loops| !loops.list().is_empty()) {
            said += &format!("\n{}", crate::loops::listed(loops));
        }
        Ok(ToolOutput::text(said))
    }
}

/// The `AutomationGet` tool.
struct Get(Automations);

#[async_trait]
impl Tool for Get {
    fn name(&self) -> &str {
        "AutomationGet"
    }

    fn kind(&self) -> &str {
        "agent.automation"
    }

    fn description(&self) -> String {
        "Read an automation: the rule, where it stands, and its log, which has a line for every event it heard and why it did or did not fire.".into()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {"name": {"type": "string", "description": "The automation."}},
            "required": ["name"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, input: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let name = req_str(&input, "name")?.trim();
        Ok(match command::about(&self.0, name, LOG_LINES) {
            Ok(about) => ToolOutput::text(text::cut(&about, 20_000)),
            Err(why) => ToolOutput::error(why),
        })
    }
}
