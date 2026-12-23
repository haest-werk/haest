//! A job Bash starts, and what the model is told of it: one asked for with
//! `run_in_background`, one a foreground call yielded into (T93), and
//! either one's call resumed from a durable run's records.

use haest_core::{
    run::{RecordError, ToolRecord},
    tool::{JsonMap, ResumeCall, ToolContext, ToolError, ToolOutput, opt_str},
};
use serde_json::json;

use crate::jobs::{JobHub, JobRecord, NewJob, told_while};

/// How a job Bash started came to be one, which decides whether a host
/// waits for its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Started {
    /// `run_in_background`: no host waits for its end, which may never come.
    Background,
    /// A foreground call that yielded (T93): its end is the call's, and
    /// every host waits for it (T168).
    Yielded,
}

/// What the model is told of job `id` it started `how` (`subagent`: the
/// subagent that did, [`ToolContext::subagent`]). TaskStop is named only
/// where the agent can call it ([`JobHub::set_task_stop_offered`]). A yielded
/// call's exit is always told ([`JobHub::awaiting`]). So is a background
/// one's, unless the host ends the run once nothing is due
/// ([`JobHub::set_settles_when_idle`]): that end kills it, so the model is
/// told of its exit only if the exit comes first, and to wait for a result
/// in the foreground instead (T169).
pub(super) fn start_message(
    jobs: Option<&JobHub>,
    id: &str,
    how: Started,
    subagent: Option<&str>,
) -> String {
    let stop = jobs.map_or_else(String::new, |j| j.how_to_stop(id));
    let told_while = told_while(subagent);
    if how == Started::Background && jobs.is_some_and(JobHub::settles_when_idle) {
        let whose = if subagent.is_some() { "main's" } else { "your" };
        format!(
            "Started background job {id}.{stop} It runs until the run ends with {whose} final answer, which stops it. If it exits before then, you are told{told_while}. To wait for its result, wait for it in the foreground instead: one call that exits once it is done, within its timeout."
        )
    } else {
        format!(
            "Started background job {id}.{stop} You will be told when it exits{told_while} -- do not poll in a loop."
        )
    }
}

/// The result of a call that left job `job` running: `said` for the model,
/// and for the host a text envelope naming the job, so it can tie the call
/// to the job's output and end.
pub(super) fn started_output(said: String, job: &str) -> ToolOutput {
    let result = json!({"kind": "text", "text": said, "job": job});
    ToolOutput::text(said).with_result(result)
}

/// Start the command as a background job and return at once (detached in a
/// durable run: [`JobHub::set_durable`]), with its start message.
pub(super) async fn run_in_background(
    jobs: &JobHub,
    command: &str,
    input: &JsonMap,
    ctx: &ToolContext,
) -> Result<ToolOutput, ToolError> {
    let mut job = NewJob::new(command);
    if let Some(description) = opt_str(input, "description")? {
        job = job.with_description(description);
    }
    let job = jobs.launch(job, ctx).await?;
    let said = start_message(Some(jobs), &job.id, Started::Background, ctx.subagent());
    Ok(started_output(said, &job.id))
}

/// A durable run's call that started a background job, resumed: what its
/// records say it did. A job recorded started was started (the hub that
/// [adopts](JobHub::adopt) it tells how it stands; the model is told of it
/// what [`start_message`] says of a job of main's started as its record
/// says: a yielded call's carries its timeout); one cut off while starting
/// may or may not run; with no job record the call ran a command in the
/// foreground, and is reported as interrupted.
pub(super) fn resumed_start(
    jobs: Option<&JobHub>,
    records: &[ToolRecord],
) -> Result<ResumeCall, RecordError> {
    let mut start = None;
    let mut running = false;
    for r in records {
        // One that does not read as a job's is skipped: another tool's, or
        // a kind a newer haest adds, which `JobRecord`'s doc says is safe.
        match r.read::<JobRecord>() {
            Ok(JobRecord::Starting(s)) => {
                let how = match s.timeout_ms {
                    Some(_) => Started::Yielded,
                    None => Started::Background,
                };
                start = Some((s.id, how));
            }
            Ok(JobRecord::Started { .. }) => running = true,
            Ok(JobRecord::Ended { .. } | JobRecord::Read { .. } | JobRecord::Told) | Err(_) => {}
        }
    }
    Ok(match (start, running) {
        // An adopted job tells main (`docs/limitations.md`).
        (Some((id, how)), true) => {
            ResumeCall::Answer(started_output(start_message(jobs, &id, how, None), &id))
        }
        (Some((id, _)), false) => ResumeCall::Answer(ToolOutput::error(format!(
            "Background job {id} was being started when this conversation stopped: whether it ran is not known. You will be told what is known of it."
        ))),
        (None, _) => ResumeCall::Report,
    })
}
