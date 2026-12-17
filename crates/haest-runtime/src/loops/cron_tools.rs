//! `CronCreate`, `CronDelete` and `CronList`, in Claude Code's shape
//! (CONTRIBUTING: same names, same base parameters): the model schedules a
//! prompt on a cron expression, ends a loop, and lists them. Main's alone,
//! beside `ScheduleWakeup`: a subagent's run is one turn, which nothing
//! wakes again. A job is a loop of the conversation's [`LoopHub`], so
//! `/loop` lists and stops it, and these see `/loop`'s loops too (in Claude
//! Code `/loop`'s fixed loops are cron jobs).

use async_trait::async_trait;
use haest_core::tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput, opt_bool, req_str};
use serde_json::{Value, json};

use super::{Cron, CronRefused, LoopHub, LoopTask, text};

/// What `durable` asks, and what haest does instead (PLAN D107): the
/// conversation's `durable` setting decides whether a loop survives a
/// restart, the same for every loop.
fn kept_note(loops: &LoopHub, asked_durable: bool) -> &'static str {
    match (loops.durable(), asked_durable) {
        (true, _) => {
            "Kept in the session file (durable turns are on, so every loop is): a resume of this session brings it back."
        }
        (false, true) => {
            "durable: true asks for a job that survives a restart, but this conversation's turns are not durable (haest's `durable` setting): it lives in this process only and ends with it."
        }
        (false, false) => "It lives in this process only and ends with it.",
    }
}

/// The `CronCreate` tool over the conversation's loops.
#[derive(Clone)]
pub(crate) struct CronCreateTool(pub(crate) LoopHub);

#[async_trait]
impl Tool for CronCreateTool {
    fn name(&self) -> &str {
        "CronCreate"
    }

    fn kind(&self) -> &str {
        "agent.cron"
    }

    fn description(&self) -> String {
        format!(
            "Schedule a prompt to run at future times in this conversation. Use for both recurring schedules and one-shot reminders.

Uses a standard 5-field cron expression in the user's local time zone: minute hour day-of-month month day-of-week. \"0 9 * * *\" means 9am local; no time zone conversion needed.

## One-shot tasks (recurring: false)

For \"remind me at X\" or \"at <time>, do Y\" requests: it runs once, then is deleted. Pin minute, hour, day-of-month and month to specific values:
  \"remind me at 2:30pm today to check the deploy\" -> cron: \"30 14 <today_dom> <today_month> *\", recurring: false
  \"tomorrow morning, run the smoke test\" -> cron: \"57 8 <tomorrow_dom> <tomorrow_month> *\", recurring: false

## Recurring jobs (recurring: true, the default)

For \"every N minutes\" / \"every hour\" / \"weekdays at 9am\" requests:
  \"*/5 * * * *\" (every 5 min), \"7 * * * *\" (hourly), \"3 9 * * 1-5\" (weekdays around 9am local)

When the request is approximate (\"every morning around 9\", \"hourly\"), pick a minute that is not 0 or 30, so jobs do not all land on the same instant; use :00 or :30 only when the user names that exact time.

## Durability

Whether a job survives a restart follows the conversation's `durable` setting, the same for every loop: with durable turns on, every job is kept in the session file and a resume of this session brings it back; with them off, a job lives in this process only. `durable` is accepted, and the result says which applies. A recurring job that missed runs while haest was not running runs once, late, right after the resume, however many runs it missed, and then keeps its schedule. A one-shot job missed meanwhile is not run: you are told, and you ask the user whether to run it now.

## Not for live watching

A job re-runs a prompt at wall-clock times. To watch a log file, a process or a command's output and hear the moment something changes, use Monitor where you have it.

## Runtime behavior

A job runs only between turns, as a turn of its own, never inside a turn that is running; a run that comes due during one waits for it to end. It runs at its minute, with no jitter. The result gives the job's next run time: tell the user that time. Recurring jobs end after {} days: they run one final time, then are deleted. Tell the user about the {}-day limit when scheduling one. A conversation holds at most {} loops and jobs.

Returns a job id you can pass to CronDelete.",
            super::LOOP_LIFE_DAYS,
            super::LOOP_LIFE_DAYS,
            super::MAX_LOOPS
        )
    }

    fn prompt_guide(&self) -> Option<String> {
        Some("Use CronCreate to run a prompt later or on a schedule (cron, local time), CronList to see the jobs, and CronDelete to end one.".into())
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "cron": {"type": "string", "description": "Standard 5-field cron expression in local time: \"M H DoM Mon DoW\" (e.g. \"*/5 * * * *\" = every 5 minutes, \"30 14 28 2 *\" = Feb 28 at 2:30pm local once)."},
                "prompt": {"type": "string", "description": "The prompt to run at each fire time."},
                "recurring": {"type": "boolean", "description": format!("true (default) = run on every cron match until deleted or ended after {} days. false = run once at the next match, then delete it. Use false for \"remind me at X\" one-shot requests with pinned minute/hour/dom/month.", super::LOOP_LIFE_DAYS)},
                "durable": {"type": "boolean", "description": "Accepted for Claude Code's shape. Whether the job survives a restart follows the conversation's `durable` setting, the same for every loop; the result says which applies."}
            },
            "required": ["cron", "prompt"],
            "additionalProperties": false
        })
    }

    /// It changes what wakes the conversation: never beside another call.
    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, input: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let loops = &self.0;
        let cron =
            Cron::parse(req_str(&input, "cron")?).map_err(|e| ToolError::Input(e.to_string()))?;
        let prompt = req_str(&input, "prompt")?.trim();
        if prompt.is_empty() {
            return Err(ToolError::Input(
                "give `prompt`: what each run sends you".into(),
            ));
        }
        // Left out (or empty) is Claude Code's default: recurring.
        let recurring = match input.get("recurring") {
            None | Some(Value::Null) => true,
            Some(Value::String(s)) if s.trim().is_empty() => true,
            Some(_) => opt_bool(&input, "recurring")?,
        };
        let asked_durable = opt_bool(&input, "durable")?;
        let task = match loops.schedule(prompt, cron, recurring) {
            Ok(task) => task,
            Err(CronRefused::TooMany) => {
                return Ok(ToolOutput::error(format!(
                    "No room for another job: {} loops and jobs run already. CronDelete ends one.",
                    super::MAX_LOOPS
                )));
            }
            Err(CronRefused::NeverRuns) => {
                return Err(ToolError::Input(format!(
                    "`{}` matches no time in the next 8 years (a date that does not exist?): nothing was scheduled",
                    req_str(&input, "cron")?.trim()
                )));
            }
        };
        let next = task.next.map_or_else(String::new, text::local_time);
        let ends = if recurring {
            format!(
                "It ends after {} days (one final run, then it is deleted); CronDelete {} ends it sooner.",
                super::LOOP_LIFE_DAYS,
                task.id
            )
        } else {
            "It runs once, then is deleted.".into()
        };
        let kind = if recurring {
            "recurring job"
        } else {
            "one-shot job"
        };
        Ok(ToolOutput::text(format!(
            "Scheduled {kind} {} ({}). Next run: {next}. {ends} {}",
            task.id,
            task.pace_text(),
            kept_note(loops, asked_durable)
        )))
    }
}

/// The `CronDelete` tool over the conversation's loops.
#[derive(Clone)]
pub(crate) struct CronDeleteTool(pub(crate) LoopHub);

#[async_trait]
impl Tool for CronDeleteTool {
    fn name(&self) -> &str {
        "CronDelete"
    }

    fn kind(&self) -> &str {
        "agent.cron"
    }

    fn description(&self) -> String {
        "Cancel a job previously scheduled with CronCreate, or any loop of this conversation by its id (CronList lists them). Removes it from the session file too when durable turns keep it there. A loop the user started with /loop ends here only when the user asks.".into()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "description": "Job id returned by CronCreate (or a loop's id from CronList)."}
            },
            "required": ["id"],
            "additionalProperties": false
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, input: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let id = req_str(&input, "id")?.trim();
        Ok(match self.0.stop(id) {
            Some(task) => {
                ToolOutput::text(format!("Cancelled job {} ({}).", task.id, task.pace_text()))
            }
            None => ToolOutput::error(format!("No job {id}. {}", listed(&self.0))),
        })
    }
}

/// The `CronList` tool over the conversation's loops.
#[derive(Clone)]
pub(crate) struct CronListTool(pub(crate) LoopHub);

#[async_trait]
impl Tool for CronListTool {
    fn name(&self) -> &str {
        "CronList"
    }

    fn kind(&self) -> &str {
        "agent.cron"
    }

    fn description(&self) -> String {
        "List every job scheduled with CronCreate, and every other loop of this conversation (/loop's, and the self-paced one ScheduleWakeup runs): its id, how it runs, its next run and its prompt.".into()
    }

    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {}, "additionalProperties": false})
    }

    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text(listed(&self.0)))
    }
}

/// Every loop, a line each, as Claude Code's CronList lists its jobs:
/// `loop-2 - cron 7 * * * * (recurring), next run Dec 17 11:07: <prompt>`.
fn listed(loops: &LoopHub) -> String {
    let tasks = loops.list();
    if tasks.is_empty() {
        return "No scheduled jobs.".into();
    }
    let lines: Vec<String> = tasks.iter().map(line).collect();
    lines.join("\n")
}

fn line(t: &LoopTask) -> String {
    let next = match t.next {
        _ if t.dormant => text::DORMANT.into(),
        None => "waits for ScheduleWakeup to schedule its next run".into(),
        Some(n) => format!("next run {}", text::local_time(n)),
    };
    format!("{} - {}, {next}: {}", t.id, t.pace_text(), t.prompt)
}

impl LoopTask {
    /// How it runs, as one phrase: `every 5m`, `cron 7 * * * * (recurring)`.
    fn pace_text(&self) -> String {
        match &self.pace {
            super::Pace::Cron { cron, recurring } => {
                let kind = if *recurring { "recurring" } else { "one-shot" };
                format!("{} ({kind})", cron.text())
            }
            _ => text::pace(self),
        }
    }
}
