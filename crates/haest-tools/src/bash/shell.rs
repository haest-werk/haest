//! One command run now, and what it did: the model's text, the transcript's
//! `shell` envelope, and the same as data ([`shell_schema`]).

use super::background::started_output;
use std::time::{Duration, Instant};

use haest_core::{
    tool::{JsonMap, TRUNCATE_CHARS, ToolContext, ToolError, ToolOutput, opt_str, truncate_middle},
    workspace::ExecOptions,
};
use serde_json::{Value, json};

use crate::jobs::{Job, JobHub, JobStatus, NewJob};

/// Run the command now and wait for it.
pub(super) async fn run_now(
    command: &str,
    timeout: Duration,
    ctx: &ToolContext,
) -> Result<ToolOutput, ToolError> {
    let started = Instant::now();
    let opts = ExecOptions::new(ctx.cwd(), timeout).with_cancel(ctx.cancel().clone());
    let r = ctx.workspace().shell(command, opts).await;
    let sep = if !r.stdout.is_empty() && !r.stderr.is_empty() {
        "\n"
    } else {
        ""
    };
    // One cut for the text and the data: the data holds nothing the text
    // does not show, so a `tool.after` hook that reads the text has read
    // all a caller gets.
    let (stdout_room, stderr_room) = shares(&r.stdout, &r.stderr);
    let (stdout, stdout_cut) = truncate_middle(&r.stdout, stdout_room);
    let (stderr, stderr_cut) = truncate_middle(&r.stderr, stderr_room);
    let truncated = stdout_cut || stderr_cut;
    let text = format!("{stdout}{sep}{stderr}");
    let note = if r.timed_out {
        format!("\n[killed after {}ms timeout]", timeout.as_millis())
    } else if ctx.cancel().is_cancelled() {
        "\n[interrupted]".to_string()
    } else {
        String::new()
    };
    let exit = if r.exit_code != 0 {
        format!("\n[exit code {}]", r.exit_code)
    } else {
        String::new()
    };
    let body = if text.is_empty() {
        "(no output)"
    } else {
        &text
    };
    Ok(ToolOutput {
        content: format!("{body}{note}{exit}"),
        // A command killed by its timeout did not succeed, whatever exit code the workspace saw.
        is_error: r.exit_code != 0 || r.timed_out,
        result: Some(json!({
            "kind": "shell",
            "stdout": stdout,
            "stderr": stderr,
            "exitCode": r.exit_code,
            "truncated": truncated,
            "durationMs": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })),
        // The call ran: what it did is data, a non-zero exit included.
        structured: Some(json!({
            "stdout": stdout,
            "stderr": stderr,
            "exitCode": r.exit_code,
            "timedOut": r.timed_out,
            "truncated": truncated,
        })),
        ..Default::default()
    })
}

/// The characters of stdout and of stderr one answer keeps,
/// [`TRUNCATE_CHARS`] between them: all of both when they fit, else each
/// its half and what the other leaves of its own.
fn shares(stdout: &str, stderr: &str) -> (usize, usize) {
    let half = TRUNCATE_CHARS / 2;
    let used = |s: &str| s.chars().take(half).count();
    (TRUNCATE_CHARS - used(stderr), TRUNCATE_CHARS - used(stdout))
}

/// [`BashTool`](super::BashTool)'s structured result: what one command did.
pub(super) fn shell_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "stdout": {"type": "string", "description": "Standard output (the middle cut when long)"},
            "stderr": {"type": "string", "description": "Standard error (the middle cut when long)"},
            "exitCode": {"type": "number", "description": "0 is success"},
            "timedOut": {"type": "boolean", "description": "The timeout killed it"},
            "truncated": {"type": "boolean", "description": "stdout or stderr was cut"}
        },
        "required": ["stdout", "stderr", "exitCode", "timedOut", "truncated"]
    })
}

/// The yield (T93): start the command through the hub and wait up to
/// `yield_for` (or the call's `timeout`, when tighter). Ended inside the
/// window: its output inline, shaped like [`run_now`]'s. Still running
/// past the yield: the job runs on in the background and the call
/// returns its start message (`started`). It stays the model's call
/// (T168): the job keeps the call's `timeout`, past which it is killed and
/// its end told as timed out, and until its end is told the model awaits
/// it ([`JobHub::awaiting`]), so a host that settles once nothing is due
/// waits for it. Past the timeout inside the window: killed, as a
/// foreground call was. Cancelled: killed and reported interrupted.
/// The job's streams arrive merged (the hub keeps one buffer), so the
/// result's `stderr` is empty and `stdout` holds both.
pub(super) async fn run_yielding(
    jobs: &JobHub,
    command: &str,
    input: &JsonMap,
    timeout: Duration,
    yield_for: Duration,
    ctx: &ToolContext,
    started: impl FnOnce(&str) -> String,
) -> Result<ToolOutput, ToolError> {
    let started_at = Instant::now();
    // Muted: finishing inside the window must not also leave an exit
    // notice behind the inline result (unmuted below when it yields).
    let mut job = NewJob::new(command).with_muted(true).with_timeout(timeout);
    if let Some(description) = opt_str(input, "description")? {
        job = job.with_description(description);
    }
    let job = jobs.launch(job, ctx).await?;
    let id = job.id.clone();
    let deadline = started_at + timeout.min(yield_for);
    let inline = |done: Option<Job>, interrupted: bool| {
        from_job(jobs, done.as_ref(), interrupted, timeout, started_at)
    };
    if let Some(done) = jobs.wait(&id, deadline, ctx.cancel()).await {
        jobs.settle_muted_inline(&id);
        return Ok(inline(Some(done), false));
    }
    if ctx.cancel().is_cancelled() {
        jobs.kill(&id);
        return Ok(inline(settle(jobs, &id).await, true));
    }
    if timeout <= yield_for {
        jobs.time_out(&id);
        let done = settle(jobs, &id).await;
        // Its end is this call's result, never a notice too. Settled after
        // the kill: unmuted while it runs, its end would be told.
        jobs.settle_muted_inline(&id);
        return Ok(inline(done, false));
    }
    // Still running past the yield: it lives on as a background job.
    jobs.unmute(&id);
    Ok(started_output(started(&id), &id))
}

/// After a kill, the job as it ends (briefly): its exit code for the
/// result, if it settles inside the grace.
async fn settle(jobs: &JobHub, id: &str) -> Option<Job> {
    let never = tokio_util::sync::CancellationToken::new();
    jobs.wait(id, Instant::now() + Duration::from_secs(2), &never)
        .await
        .or_else(|| jobs.get(id))
}

/// One yielded job's inline result, shaped as [`run_now`]'s: combined
/// output, exit note, the same data a program reads (streams merged).
/// Its own timeout ended it when it ended [`JobStatus::TimedOut`].
fn from_job(
    jobs: &JobHub,
    job: Option<&Job>,
    interrupted: bool,
    timeout: Duration,
    started: Instant,
) -> ToolOutput {
    let (fresh, missed) = match job.and_then(|j| jobs.take(&j.id)) {
        Some(t) => (t.fresh, t.missed),
        None => (String::new(), 0),
    };
    let timed_out = job.is_some_and(|j| j.status == JobStatus::TimedOut);
    let (text, cut) = truncate_middle(&fresh, TRUNCATE_CHARS);
    let truncated = cut || missed > 0;
    let exit_code = job.and_then(|j| j.exit_code).unwrap_or(-1);
    let note = if timed_out {
        format!("\n[killed after {}ms timeout]", timeout.as_millis())
    } else if interrupted {
        "\n[interrupted]".to_string()
    } else {
        String::new()
    };
    let exit = if exit_code != 0 {
        format!("\n[exit code {exit_code}]")
    } else {
        String::new()
    };
    let body = if text.is_empty() {
        "(no output)"
    } else {
        &text
    };
    ToolOutput {
        content: format!("{body}{note}{exit}"),
        is_error: exit_code != 0 || timed_out,
        result: Some(json!({
            "kind": "shell",
            "stdout": text,
            "stderr": "",
            "exitCode": exit_code,
            "truncated": truncated,
            "durationMs": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })),
        structured: Some(json!({
            "stdout": text,
            "stderr": "",
            "exitCode": exit_code,
            "timedOut": timed_out,
            "truncated": truncated,
        })),
        ..Default::default()
    }
}
