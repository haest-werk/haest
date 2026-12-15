//! Monitor: a background command whose every output line reaches the agent
//! that started it as a message, then how it ended (T81). The way to be
//! told of each of several events, where a series of sleep-then-check calls
//! was the only way before. One event needs no Monitor: a single foreground
//! Bash call that exits once it holds.
//!
//! A Monitor is a job of the conversation's [`JobHub`] ([`JobHub::monitor`]):
//! TaskStop stops it where the host offers one ([`JobHub::set_task_stop_offered`]),
//! and its messages go where its end goes ([`JobHub::set_subagents`]).

use std::time::Duration;

use async_trait::async_trait;
use haest_core::tool::{
    JsonMap, Tool, ToolContext, ToolError, ToolOutput, opt_count, opt_str, req_str,
};
use serde_json::{Value, json};

use crate::{
    canonical::{MONITOR_CANONICAL, pick},
    jobs::{JobHub, MAX_MONITOR_LINES, NewJob, told_while},
};

/// A Monitor's timeout when the call names none: five minutes.
const MONITOR_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// The most a call may ask for: thirty minutes.
const MONITOR_MAX_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// The least: a second.
const MONITOR_MIN_TIMEOUT: Duration = Duration::from_secs(1);

/// The Monitor tool (`Monitor`, kind `shell.exec`) over `jobs`:
/// [`builtin_tools`](crate::builtin_tools) adds it after Bash with
/// [`BashOptions::with_monitor`](crate::BashOptions::with_monitor).
#[derive(Debug)]
pub(crate) struct MonitorTool {
    jobs: JobHub,
}

impl MonitorTool {
    pub(crate) fn new(jobs: JobHub) -> Self {
        Self { jobs }
    }
}

#[async_trait]
impl Tool for MonitorTool {
    fn name(&self) -> &str {
        "Monitor"
    }
    fn kind(&self) -> &str {
        "shell.monitor"
    }
    fn description(&self) -> String {
        format!(
            "Start a monitor: a command that runs in the background while each line it prints reaches you as a message, then one more when it ends, saying how and how many lines it told. The messages are the monitor's, not the user's. It watches a command's output only: never start one to wait for a subagent's answer or a background job's end, which come as messages without it.

After starting it, go on with other work, or end your turn when nothing else is left: its messages wake you (a subagent hears them only while its turn runs; after its final answer they go to main). Never sleep, poll or run the command again to wait for them.

Pick by how many messages you need:
- One (the server is up, the build ended): not Monitor, but one foreground Bash call that exits once it holds (`until grep -q ready app.log; do sleep 2; done`).
- One per occurrence, until a known end (each failed test, until the run ends): a command that prints lines, then exits.
- One per occurrence, until the monitor expires (every error line): a command that never ends on its own (`tail -f app.log | grep --line-buffered ERROR`).

A command that never ends stays armed until its timeout, so never use one for a single message. Every stage of a pipe must print each line as it comes, or its lines wait in its buffer: `grep --line-buffered`, `awk` with `fflush()`; `head` cannot. Lines it prints on stderr count too.

Silence is not success: match every way the watched thing can end, not only the good one (`grep -E --line-buffered 'ready|error|FAILED|panicked|Killed'`). If it crashed now, would your filter print anything?

Each line is a message, so print only what matters: a monitor that prints more than {MAX_MONITOR_LINES} lines in a minute is stopped; start it again with a narrower filter. Lines printed together arrive as one message. It is killed after `timeout_ms` (default {} minutes, at most {}), and you are told; start it again if you still need it.{}",
            MONITOR_TIMEOUT.as_secs() / 60,
            MONITOR_MAX_TIMEOUT.as_secs() / 60,
            // Only where the agents have it (T168).
            if self.jobs.task_stop_offered() {
                " TaskStop stops it early."
            } else {
                ""
            }
        )
    }
    fn prompt_guide(&self) -> Option<String> {
        Some("Use Monitor to be told of each of several events a command prints as they happen (every error line, each failed test); for one event, one foreground Bash call that waits for it; never to wait for a subagent, whose answer arrives on its own.".into())
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": {"type": "string", "description": "Each line it prints is a message; its exit ends the monitor"},
                "description": {"type": "string", "description": "What it watches, shown on every message"},
                "timeout_ms": {"type": "integer", "description": format!("Milliseconds until it is killed (default {}, max {})", MONITOR_TIMEOUT.as_millis(), MONITOR_MAX_TIMEOUT.as_millis())}
            },
            "required": ["command", "description"]
        })
    }
    fn canonical_input(&self, input: &JsonMap) -> JsonMap {
        pick(input, MONITOR_CANONICAL)
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        if input.contains_key("timeout") {
            return Err(ToolError::Input(
                "Monitor's timeout is timeout_ms now (integer milliseconds)".into(),
            ));
        }
        let command = req_str(&input, "command")?;
        let mut job = NewJob::new(command);
        if let Some(description) = opt_str(&input, "description")? {
            job = job.with_description(description);
        }
        let timeout = opt_count(&input, "timeout_ms")?
            .map_or(MONITOR_TIMEOUT, Duration::from_millis)
            .clamp(MONITOR_MIN_TIMEOUT, MONITOR_MAX_TIMEOUT);
        let job = (self.jobs)
            .monitor(job, timeout, ctx)
            .map_err(|e| self.jobs.refused(e))?;
        let id = &job.id;
        Ok(ToolOutput::text(format!(
            "Monitor {id} started. Each line it prints reaches you as a message, and you are told when it ends{}. Meanwhile go on with other work, or end your turn if nothing else is left; never sleep or poll to wait for it.{}",
            told_while(ctx.subagent()),
            self.jobs.how_to_stop(id)
        )))
    }
}

#[cfg(test)]
mod tests;
