//! One command run now, and what it did: the model's text, the transcript's
//! `shell` envelope, and the same as data ([`shell_schema`]).

use std::time::{Duration, Instant};

use haest_core::{
    tool::{TRUNCATE_CHARS, ToolContext, ToolError, ToolOutput, truncate_middle},
    workspace::ExecOptions,
};
use serde_json::{Value, json};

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
