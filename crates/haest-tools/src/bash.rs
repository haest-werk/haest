//! Bash: run one shell command in the session working directory, through the
//! workspace -- the real bash, or the sandbox's simulated one ([`BashTool`]).
//!
//! With a job hub ([`BashOptions::with_jobs`]) it also takes `run_in_background`:
//! the command keeps running and the call returns at once ([`crate::jobs`]);
//! BashOutput and KillShell ([`crate::bash_jobs`]) read and stop it.

mod shell;
mod wait;

use std::time::Duration;

use async_trait::async_trait;
use haest_core::{
    ToolCall,
    run::{RecordError, ToolRecord},
    tool::{
        JsonMap, ResumeCall, TRUNCATE_CHARS, Tool, ToolContext, ToolError, ToolOutput, opt_bool,
        opt_count, opt_str, req_str,
    },
};
use serde_json::{Value, json};

use crate::{
    canonical::pick,
    jobs::{JobHub, JobRecord, NewJob},
};
use shell::{run_now, shell_schema};

const MIN_TIMEOUT: Duration = Duration::from_secs(1);
/// A Bash call's timeout when it names none, unless
/// [`BashOptions::with_default_timeout`] sets another: two minutes.
pub const BASH_TIMEOUT: Duration = Duration::from_secs(120);
/// The most a Bash call may ask for, unless
/// [`BashOptions::with_max_timeout`] sets another: ten minutes.
pub const BASH_MAX_TIMEOUT: Duration = Duration::from_secs(600);

/// What a host sets on the Bash tool.
///
/// The default: a [`BASH_TIMEOUT`] timeout, [`BASH_MAX_TIMEOUT`] at most, no
/// background jobs. haest-runtime sets both from haest's `[timeouts] bash`
/// and `bash_max`.
///
/// ```
/// use std::time::Duration;
///
/// use haest_tools::{BashOptions, BashTool, JobHub, NoInbox};
///
/// let jobs = JobHub::new(NoInbox);
/// let bash = BashTool::new(
///     BashOptions::default()
///         .with_default_timeout(Duration::from_secs(30))
///         .with_jobs(jobs.clone()),
/// );
/// # let _ = bash;
/// ```
#[derive(Debug, Clone)]
pub struct BashOptions {
    default_timeout: Duration,
    max_timeout: Duration,
    jobs: Option<JobHub>,
    guidance: bool,
}

impl Default for BashOptions {
    fn default() -> Self {
        Self {
            default_timeout: BASH_TIMEOUT,
            max_timeout: BASH_MAX_TIMEOUT,
            jobs: None,
            guidance: false,
        }
    }
}

impl BashOptions {
    /// The timeout when a call names none (clamped to 1 s..the max timeout).
    #[must_use]
    pub fn with_default_timeout(mut self, timeout: Duration) -> Self {
        self.default_timeout = timeout;
        self
    }

    /// The most a call may ask for, in place of [`BASH_MAX_TIMEOUT`] (1 s at
    /// least). A sandbox workspace has a ceiling of its own: raise it to
    /// match (haest-workspace's `SandboxWorkspace::with_max_timeout`).
    #[must_use]
    pub fn with_max_timeout(mut self, timeout: Duration) -> Self {
        self.max_timeout = timeout;
        self
    }

    /// Background jobs on `jobs`: Bash takes `run_in_background`, and
    /// [`builtin_tools`](crate::builtin_tools) adds BashOutput and KillShell.
    /// Without one, neither.
    #[must_use]
    pub fn with_jobs(mut self, jobs: JobHub) -> Self {
        self.jobs = Some(jobs);
        self
    }

    /// The job hub, if any.
    pub fn jobs(&self) -> Option<&JobHub> {
        self.jobs.as_ref()
    }

    /// Whether the description teaches waiting, with background jobs on: a
    /// command that waits for a condition runs in the background, never a
    /// foreground sleep. Off by default, which keeps haest 0.8.0's text;
    /// haest-runtime sets it from haest's `tool_guidance`.
    #[must_use]
    pub fn with_guidance(mut self, on: bool) -> Self {
        self.guidance = on;
        self
    }
}

/// The Bash tool (`Bash`, kind `shell.exec`): one command line in the
/// workspace's shell ([`Workspace::shell`](haest_core::workspace::Workspace::shell)),
/// in the context's `cwd`.
///
/// Input: `command`, and optional `description` and `timeout` (ms, clamped to
/// 1 s..[`BASH_MAX_TIMEOUT`] or [`BashOptions::with_max_timeout`]'s; default
/// [`BASH_TIMEOUT`], or [`BashOptions::with_default_timeout`]'s). With a job hub it
/// also takes `run_in_background`, which starts a [`JobHub`] job and returns
/// at once with its id.
///
/// The model gets stdout then stderr, kept to haest-core's
/// [`TRUNCATE_CHARS`] (the middle cut), with a note when the
/// timeout killed it, when the call was interrupted, or when it exited
/// non-zero; any of those makes the result an error. The transcript gets a
/// `shell` envelope: stdout, stderr, exit code, duration. A caller that reads
/// results as data (a Code program) gets
/// `{ stdout, stderr, exitCode, timedOut, truncated }`
/// ([`ToolOutput::structured`]), also for a non-zero exit. Each call is a
/// fresh shell: `cd` does not persist.
///
/// # Examples
///
/// ```
/// use haest_core::{fs::MemFs, tool::{JsonMap, Tool, ToolContext}};
/// use haest_tools::BashTool;
/// use haest_workspace::SandboxWorkspace;
/// use serde_json::json;
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), haest_core::error::BoxError> {
/// let ctx = ToolContext::new("/", SandboxWorkspace::over(MemFs::new()));
/// let bash = BashTool::default();
/// let input: JsonMap = serde_json::from_value(json!({"command": "echo hi; exit 3"}))?;
/// let out = bash.execute(input, &ctx).await?;
/// assert!(out.is_error);
/// assert_eq!(out.content, "hi\n\n[exit code 3]");
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct BashTool {
    default_timeout: Duration,
    max_timeout: Duration,
    jobs: Option<JobHub>,
    guidance: bool,
}

impl BashTool {
    /// Bash with `opts`; the default timeout is clamped to 1 s..the max.
    pub fn new(opts: BashOptions) -> Self {
        let max_timeout = opts.max_timeout.max(MIN_TIMEOUT);
        Self {
            default_timeout: opts.default_timeout.clamp(MIN_TIMEOUT, max_timeout),
            max_timeout,
            jobs: opts.jobs,
            guidance: opts.guidance,
        }
    }

    /// The call's timeout: its own (in ms) or the default, always within 1 s..the max.
    fn timeout(&self, input: &JsonMap) -> Result<Duration, ToolError> {
        let asked =
            opt_count(input, "timeout")?.map_or(self.default_timeout, Duration::from_millis);
        Ok(asked.clamp(MIN_TIMEOUT, self.max_timeout))
    }
}

impl Default for BashTool {
    fn default() -> Self {
        Self::new(BashOptions::default())
    }
}

/// Start the command as a background job and return at once (detached in a
/// durable run: [`JobHub::set_durable`]).
async fn run_in_background(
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
    Ok(ToolOutput::text(started(&job.id)))
}

/// What the model is told of a job it started.
fn started(id: &str) -> String {
    format!(
        "Started background job {id}. Read its output with BashOutput (bash_id \"{id}\"), stop it with KillShell. You will be told when it exits -- do not poll in a loop."
    )
}

/// A durable run's call that started a background job, resumed: what its
/// records say it did. A job recorded started was started (the hub that
/// [adopts](JobHub::adopt) it tells how it stands); one cut off while
/// starting may or may not run; with no job record the call ran a command
/// in the foreground, and is reported as interrupted.
fn resumed_start(records: &[ToolRecord]) -> Result<ResumeCall, RecordError> {
    let mut start = None;
    let mut running = false;
    for r in records {
        // One that does not read as a job's is skipped: another tool's, or
        // a kind a newer haest adds, which `JobRecord`'s doc says is safe.
        match r.read::<JobRecord>() {
            Ok(JobRecord::Starting(s)) => start = Some(s.id),
            Ok(JobRecord::Started { .. }) => running = true,
            Ok(JobRecord::Ended { .. } | JobRecord::Read { .. } | JobRecord::Told) | Err(_) => {}
        }
    }
    Ok(match (start, running) {
        (Some(id), true) => ResumeCall::Answer(ToolOutput::text(started(&id))),
        (Some(id), false) => ResumeCall::Answer(ToolOutput::error(format!(
            "Background job {id} was being started when this conversation stopped: whether it ran is not known. You will be told what is known of it."
        ))),
        (None, _) => ResumeCall::Report,
    })
}

#[async_trait]
impl Tool for BashTool {
    fn name(&self) -> &str {
        "Bash"
    }
    fn kind(&self) -> &str {
        "shell.exec"
    }
    fn description(&self) -> String {
        let background = match (&self.jobs, self.guidance) {
            (None, _) => "",
            (Some(_), true) => wait::BACKGROUND,
            (Some(_), false) => wait::BACKGROUND_PLAIN,
        };
        format!(
            "Run a bash command in the working directory and return combined stdout+stderr and the exit code. Each call is a fresh shell (cd does not persist). Default timeout {}s, max {}s.{background} Prefer Read/Grep/Glob for reading and searching files.",
            self.default_timeout.as_secs(),
            self.max_timeout.as_secs()
        )
    }
    /// A program's call resolves to the data, a non-zero exit too.
    fn program_description(&self) -> String {
        let background = if self.jobs.is_some() {
            " With run_in_background the command keeps running and the call resolves to a string, the job's start message."
        } else {
            ""
        };
        format!(
            "Run a bash command in the working directory. It resolves to stdout and stderr apart, exitCode and timedOut: a non-zero exit or a timeout is data to test, not a throw. truncated is set when the output was cut: the two streams share {TRUNCATE_CHARS} characters. Each call is a fresh shell (cd does not persist). Default timeout {}s, max {}s.{background}",
            self.default_timeout.as_secs(),
            self.max_timeout.as_secs()
        )
    }
    fn prompt_guide(&self) -> Option<String> {
        Some("Use Bash for builds, tests, git and programs no other tool covers.".into())
    }
    fn parameters(&self) -> Value {
        let most = self.max_timeout.as_millis();
        let mut p = json!({
            "type": "object",
            "properties": {
                "command": {"type": "string", "description": "The command to run"},
                "description": {"type": "string", "description": "Short description of what the command does"},
                "timeout": {"type": "number", "description": format!("Timeout in milliseconds (max {most})")}
            },
            "required": ["command"]
        });
        if self.jobs.is_some() {
            p["properties"]["run_in_background"] = json!({
                "type": "boolean",
                "description": "Start the command and return at once (dev servers, long builds, watchers)"
            });
        }
        p
    }
    /// What the command did, a non-zero exit included; a background start
    /// is its text (the job's id).
    fn output_schema(&self) -> Option<Value> {
        Some(if self.jobs.is_some() {
            json!({"anyOf": [
                shell_schema(),
                {"type": "string", "description": "run_in_background: the job's start message"}
            ]})
        } else {
            shell_schema()
        })
    }
    fn canonical_input(&self, input: &JsonMap) -> JsonMap {
        pick(
            input,
            &[
                ("command", "command"),
                ("description", "description"),
                ("timeoutMs", "timeout"),
            ],
        )
    }
    /// A call cut off by a stop is reported as interrupted (a command may
    /// have run); one that started a durable run's background job answers
    /// from its records: started, or cut off while starting.
    fn on_resume_call(
        &self,
        _call: &ToolCall,
        records: &[ToolRecord],
    ) -> Result<ResumeCall, RecordError> {
        resumed_start(records)
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let command = req_str(&input, "command")?;
        let background = opt_bool(&input, "run_in_background")?;
        match &self.jobs {
            Some(jobs) if background => run_in_background(jobs, command, &input, ctx).await,
            _ => run_now(command, self.timeout(&input)?, ctx).await,
        }
    }
}

#[cfg(test)]
mod tests;
