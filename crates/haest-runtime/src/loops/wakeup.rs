//! `ScheduleWakeup`, in Claude Code's shape (CONTRIBUTING: same name, same
//! base parameters): the model asks for a self-paced loop's next run, or
//! ends it. Main's alone (as Wait and StopCode are, PLAN D95's precedent):
//! a subagent's run is one turn, which nothing wakes again.

use async_trait::async_trait;
use haest_core::tool::{
    JsonMap, Tool, ToolContext, ToolError, ToolOutput, opt_bool, opt_num, opt_str,
};
use serde_json::{Value, json};

use super::{LoopHub, text};

/// The shortest and the longest wait, in seconds: Claude Code clamps the
/// same.
const DELAY_SECONDS: (u64, u64) = (60, 3600);

/// `prompt` without a leading `/loop` command word, trimmed.
fn without_loop_command(prompt: &str) -> &str {
    let prompt = prompt.trim();
    prompt
        .strip_prefix("/loop")
        .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        .unwrap_or(prompt)
        .trim()
}

/// The `ScheduleWakeup` tool over the conversation's loops.
#[derive(Clone)]
pub(crate) struct ScheduleWakeupTool(pub(crate) LoopHub);

#[async_trait]
impl Tool for ScheduleWakeupTool {
    fn name(&self) -> &str {
        "ScheduleWakeup"
    }

    fn kind(&self) -> &str {
        "agent.wakeup"
    }

    fn description(&self) -> String {
        format!(
            "Schedule when a self-paced loop runs again, or end it. Use it when the user wants something repeated until a goal is met or checked again later (\"loop until the tests pass\", \"keep checking the deploy\", \"check back on this in 20 minutes\", /loop with no interval): do the work now, then call this before you end your turn; the prompt arrives again after the delay as a turn of its own, between turns only. With no self-paced loop running, this starts one. Each run is a per-turn choice: a run that should not continue ends the loop with `stop: true` (the loop's normal end), and a turn that ends with neither is reminded once, then the loop ends. The delay is clamped to {}-{} seconds; pick it from what you saw (a quiet wait longer, lots in flight shorter). Do NOT schedule a wakeup to wait for a subagent, a Monitor or a background job you started: their news wakes you without it. A loop ends after {} days.",
            DELAY_SECONDS.0,
            DELAY_SECONDS.1,
            super::LOOP_LIFE_DAYS
        )
    }

    fn prompt_guide(&self) -> Option<String> {
        Some("Use ScheduleWakeup to run a self-paced loop again later, and with stop: true to end it once its goal is met; never to wait for work that reports back by itself.".into())
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "delaySeconds": {"type": "number", "description": format!("Seconds from now to the next run, clamped to [{}, {}]. Required unless `stop` is true.", DELAY_SECONDS.0, DELAY_SECONDS.1)},
                "prompt": {"type": "string", "description": "What the next run sends you, complete on its own: the goal and when the loop is done (say: stop with ScheduleWakeup stop: true and tell the user). Required unless `stop` is true; the loop's own prompt when left out."},
                "reason": {"type": "string", "description": "One short sentence on why this delay; the user sees it."},
                "stop": {"type": "boolean", "description": "true ends the self-paced loop now: no further runs. Every other field is ignored."},
                "noop": {"type": "boolean", "description": "Informational: true when this run changed nothing (\"still waiting\"), false when it did something worth keeping. It changes nothing about the loop."}
            },
            "additionalProperties": false
        })
    }

    /// It changes what wakes the conversation: never beside another call.
    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, input: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let loops = &self.0;
        if opt_bool(&input, "stop")? {
            let said = match loops.stop_self_paced() {
                Some(task) => format!("Loop {} ended: no further runs.", task.id),
                None => "No self-paced loop runs: nothing to stop.".into(),
            };
            return Ok(ToolOutput::text(said));
        }
        let Some(seconds) = opt_num(&input, "delaySeconds")? else {
            return Err(ToolError::Input(
                "give `delaySeconds` (or `stop: true` to end the loop)".into(),
            ));
        };
        // A negative or NaN delay is the shortest; the cast saturates.
        let seconds = (seconds.max(0.0) as u64).clamp(DELAY_SECONDS.0, DELAY_SECONDS.1);
        // Claude Code's models pass the /loop input to re-enter its skill:
        // here the loop itself runs it again, so the command goes.
        let prompt = opt_str(&input, "prompt")?
            .map(without_loop_command)
            .filter(|p| !p.is_empty());
        if prompt.is_none() && !loops.self_paced() {
            return Err(ToolError::Input(
                "give `prompt`: what the next run sends you".into(),
            ));
        }
        let Ok((task, started)) = loops.wake_in(seconds * 1000, prompt) else {
            return Ok(ToolOutput::error(format!(
                "No room for another loop: {} run already.",
                super::MAX_LOOPS
            )));
        };
        let reason = opt_str(&input, "reason")?.map_or(String::new(), |r| format!(" ({r})"));
        let begun = if started { "started; it " } else { "" };
        Ok(ToolOutput::text(format!(
            "Loop {} {begun}runs again in {}{reason}. Finish this run's reply and end your turn; a later run ends the loop with stop: true.",
            task.id,
            text::span(seconds * 1000)
        )))
    }
}
