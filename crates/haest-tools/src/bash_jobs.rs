//! BashOutput: reading a background job's output ([`crate::jobs`]).
//! [`job_tools`] makes it over a [`JobHub`];
//! [`builtin_tools`](crate::builtin_tools) adds it after Bash when
//! [`BashOptions::with_jobs`](crate::BashOptions::with_jobs) set a hub.
//! Stopping a job is TaskStop's (`task_id` or the deprecated `shell_id`),
//! which needs the agent hub beside this one (T94 S4).
//!
//! Keys follow the common agent-tool convention (`bash_id`, `shell_id`), so
//! models already know the calls.

use async_trait::async_trait;
use haest_core::tool::{
    JsonMap, TRUNCATE_CHARS, Tool, ToolContext, ToolError, ToolOutput, req_str, truncate_middle,
};
use serde_json::{Value, json};

use crate::{
    canonical::pick,
    jobs::{JobHub, MAX_BUFFER},
};
use haest_core::{ToolRef, Tools};

/// No job `id`: the error names the ones running.
fn unknown(jobs: &JobHub, id: &str) -> ToolError {
    let running: Vec<String> = jobs.running().into_iter().map(|j| j.id).collect();
    let running = if running.is_empty() {
        "none".to_string()
    } else {
        running.join(", ")
    };
    ToolError::Input(format!("no background job \"{id}\"; running: {running}"))
}

fn id_schema(key: &str) -> Value {
    json!({
        "type": "object",
        "properties": {key: {"type": "string", "description": "The job id, e.g. \"b1\""}},
        "required": [key]
    })
}

/// BashOutput: a background job's output since the model last looked, and how
/// the job stands.
#[derive(Debug)]
struct BashOutputTool {
    jobs: JobHub,
}

#[async_trait]
impl Tool for BashOutputTool {
    fn name(&self) -> &str {
        "BashOutput"
    }
    fn kind(&self) -> &str {
        "shell.output"
    }
    fn canonical_input(&self, input: &JsonMap) -> JsonMap {
        pick(input, &[("id", "bash_id")])
    }
    fn description(&self) -> String {
        "New output of a background job since you last read it, and whether it is still running."
            .into()
    }
    fn prompt_guide(&self) -> Option<String> {
        Some("Use BashOutput to read what a background job printed so far when your next step needs it, never in a loop.".into())
    }
    fn parameters(&self) -> Value {
        id_schema("bash_id")
    }
    async fn execute(&self, input: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let id = req_str(&input, "bash_id")?;
        let got = self.jobs.take(id).ok_or_else(|| unknown(&self.jobs, id))?;
        let missed = if got.missed > 0 {
            format!(
                "[{} bytes dropped: the buffer keeps the last {MAX_BUFFER}]\n",
                got.missed
            )
        } else {
            String::new()
        };
        let body = if got.fresh.is_empty() {
            "(no new output)".to_string()
        } else {
            truncate_middle(&got.fresh, TRUNCATE_CHARS).0
        };
        Ok(ToolOutput::text(format!(
            "Job {id} ({}): {}\n{missed}{body}",
            got.job.command,
            got.job.state()
        )))
    }
}

/// The tool that reads the jobs of `jobs`:
///
/// - **BashOutput** (input `bash_id`): the job's output since the model last
///   looked, and how it stands. Reading marks the output read (so it is not
///   read-only). When the job printed more than the 1 MB buffer holds between
///   two looks, a note says how many bytes were dropped.
///
/// An unknown id is an input error that lists the running jobs.
pub fn job_tools(jobs: JobHub) -> Tools {
    Tools::from_iter([ToolRef::new(BashOutputTool { jobs })])
}

#[cfg(test)]
mod tests;
