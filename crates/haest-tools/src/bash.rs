//! Bash: run one shell command in the session working directory, through the
//! workspace -- the real bash, or the sandbox's simulated one ([`BashTool`]).
//!
//! With a job hub ([`BashOptions::with_jobs`]) it also takes `run_in_background`:
//! the command keeps running and the call returns at once ([`crate::jobs`]);
//! its end is told to the model with the end of what it printed (where the
//! host ends the run once nothing is due, only if it comes before that
//! end, which kills it), and TaskStop stops it where the host offers one.

mod background;
mod file_tools;
mod options;
mod shell;
mod wait;

pub(crate) use file_tools::FileTools;
pub use options::BashOptions;

use std::time::Duration;

use async_trait::async_trait;
use haest_core::{
    ToolCall,
    run::{RecordError, ToolRecord},
    tool::{
        JsonMap, ResumeCall, TRUNCATE_CHARS, Tool, ToolContext, ToolError, ToolOutput, opt_bool,
        opt_count, req_str,
    },
};
use serde_json::{Value, json};

use crate::{
    canonical::{BASH_CANONICAL, pick},
    jobs::JobHub,
};
use background::{Started, resumed_start, run_in_background, start_message};
use shell::{run_now, shell_schema};

const MIN_TIMEOUT: Duration = Duration::from_secs(1);
/// A Bash call's timeout when it names none, unless
/// [`BashOptions::with_default_timeout`] sets another: two minutes.
pub const BASH_TIMEOUT: Duration = Duration::from_secs(120);
/// The most a Bash call may ask for, unless
/// [`BashOptions::with_max_timeout`] sets another: ten minutes.
pub const BASH_MAX_TIMEOUT: Duration = Duration::from_secs(600);
/// How long a foreground Bash call runs before it yields into a
/// background job (T93), when a host sets
/// [`BashOptions::with_yield`]: ten seconds (haest-runtime's
/// `[timeouts] bash_yield` default).
pub const BASH_YIELD: Duration = Duration::from_secs(10);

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
    yield_time: Duration,
    guidance: bool,
    file_tools: FileTools,
}

impl BashTool {
    /// Bash with `opts`; the default timeout is clamped to 1 s..the max.
    pub fn new(opts: BashOptions) -> Self {
        let max_timeout = opts.max_timeout.max(MIN_TIMEOUT);
        Self {
            default_timeout: opts.default_timeout.clamp(MIN_TIMEOUT, max_timeout),
            max_timeout,
            jobs: opts.jobs,
            yield_time: opts.yield_time,
            guidance: opts.guidance,
            file_tools: opts.file_tools,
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
        let yield_text = if self.jobs.is_some() && self.yield_time > Duration::ZERO {
            format!(
                " A command still running after {}s yields: it keeps running as a background job, the call returns its start message, and you are told when it exits -- go on with other work meanwhile, do not poll.",
                self.yield_time.as_secs()
            )
        } else {
            String::new()
        };
        // With guidance on, every call says what it does, as Claude Code
        // asks of its Bash; a background job is named by it.
        let describe = if self.guidance {
            " Set description on every call: what the command does, in a few clear words of active voice (\"Run the workspace tests\", \"Show the working tree status\")."
        } else {
            ""
        };
        // Only the file tools offered beside it (T169).
        let prefer = self.file_tools.prefer();
        format!(
            "Run a bash command in the working directory and return combined stdout+stderr and the exit code. Each call is a fresh shell (cd does not persist). Default timeout {}s, max {}s.{background}{yield_text}{describe}{prefer}",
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
    /// With guidance off, haest 0.8.0's line: "anything else" reads as
    /// leave to run another agent program through it (T81).
    fn prompt_guide(&self) -> Option<String> {
        Some(if self.guidance {
            "Use Bash for builds, tests, git and programs no other tool covers.".into()
        } else {
            "Use Bash for builds, tests, git and anything else.".into()
        })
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
        pick(input, BASH_CANONICAL)
    }
    /// A call cut off by a stop is reported as interrupted (a command may
    /// have run); one that started a durable run's background job answers
    /// from its records: started, or cut off while starting.
    fn on_resume_call(
        &self,
        _call: &ToolCall,
        records: &[ToolRecord],
    ) -> Result<ResumeCall, RecordError> {
        resumed_start(self.jobs.as_ref(), records)
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let command = req_str(&input, "command")?;
        let background = opt_bool(&input, "run_in_background")?;
        match &self.jobs {
            Some(jobs) if background => run_in_background(jobs, command, &input, ctx).await,
            // The yield (T93): a model's foreground call runs through the
            // hub and waits up to the yield; a program's call never
            // yields (it asked for data, with its own timeouts).
            Some(jobs) if self.yield_time > Duration::ZERO && !ctx.is_program() => {
                let timeout = self.timeout(&input)?;
                let yield_for = self.yield_time;
                let started =
                    |id: &str| start_message(Some(jobs), id, Started::Yielded, ctx.subagent());
                shell::run_yielding(jobs, command, &input, timeout, yield_for, ctx, started).await
            }
            _ => run_now(command, self.timeout(&input)?, ctx).await,
        }
    }
}

#[cfg(test)]
mod tests;
