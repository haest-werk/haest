//! The real workspace: the host's disk and the host's bash. The opt-out from
//! the sandbox, and always what the HOST itself uses for its own files (session
//! log, config) -- through the same [`Fs`](haest_core::fs::Fs) interface as everything else
//! ([`RealFs`]).
//!
//! Children get their own process group so a timeout or an interrupt kills the
//! whole tree, not just bash. Every child runs with the [`ChildEnv`] the host
//! handed in and nothing else; a program is found on THAT env's `PATH`.

mod detach;
mod exec;
mod fs;
mod job;
mod lock;
mod pipe;
mod process;
mod replace;
mod write;

use async_trait::async_trait;
use haest_core::{
    ChildEnv,
    fs::FsRef,
    workspace::{
        DetachRef, EXIT_NOT_FOUND, ExecOptions, ExecResult, OutputChunks, Workspace, WorkspaceMode,
    },
};

pub use fs::RealFs;
pub use job::{JobWrapper, JobWrapperError, run_job_wrapper};

/// The real disk and the real `bash`: the workspace where the agent's edits
/// land on disk at once and its commands are real programs.
///
/// - A tool that rewrites a file that is there (Edit, Write over one, and
///   GenerateImage over one at the path the model named) replaces it whole
///   or not at all ([`Fs::write_whole`] on [`RealFs`]):
///   the new text goes into a new file beside it, which takes its
///   permission bits and is renamed over it, so a disk that fills up, or a
///   kill, partway leaves the human's file as it was, and the tool fails
///   with the disk's error. On a disk that reads two spellings of a name
///   as one (`readme.md` and `README.md` on macOS's default), the system
///   decides which one the file goes by afterwards, as for any program that
///   saves by renaming: APFS keeps the name it holds, HFS+, exFAT and FAT
///   take the model's. The trade-offs are the overlay apply's:
///   the file does not keep its extended attributes or ACLs, and whatever
///   holds the old file keeps it (a process that has it open, as a log a
///   server appends to or `tail -f`, an inotify watch on it, a container
///   it is bind-mounted into on its own, whose reload then reads the old
///   text). The disk needs room for a second copy, and a kill partway can
///   leave a `.haest-*` file beside it, no more open than the file. A file
///   with another hard link or a symlink, and one in a directory that takes
///   no new name, is written in place: a full disk still cuts it short, and
///   the tool says so. What it cannot replace is in [`RealFs`]'s doc.
/// - [`Workspace::shell`] runs `bash -c <command>`; [`Workspace::run`] runs a
///   program with its argv, no shell parsing. A bare program name is looked up
///   on the `PATH` in the [`ChildEnv`] (`/usr/bin:/bin` when it has none), a
///   name with a `/` is taken from the call's `cwd`. Not found: exit 127 and
///   `<program>: command not found` on stderr. An empty argv: exit 127.
/// - A child gets the [`ChildEnv`] and nothing else of the host's environment,
///   plus `TERM=dumb` and `NO_COLOR=1`. Its stdin is empty, unless the host
///   hands one in ([`RealWorkspace::shell_with_stdin`]).
/// - A child leads its own process group. The call's timeout and its cancel
///   token both kill the whole group (`npm run dev` spawning node spawning
///   esbuild), as does dropping the call's future before it ends. A timeout
///   sets [`ExecResult::timed_out`]; a killed child reports exit `128 + 9`.
///   A signal to the host or the terminal's hangup does not reach the
///   group: a host that ends without dropping its calls ends them first
///   with [`end_children`](haest_core::children::end_children).
/// - A call ends when the child has exited AND its output pipes have closed:
///   a command that leaves a process behind holding them (`server &`) runs
///   until that process closes them or the timeout kills the group. When the
///   call ends without them (a timeout, a cancel, a drop), haest stops
///   reading the pipes; a process that left the group and writes to them
///   again gets SIGPIPE.
/// - Output is decoded as UTF-8, invalid bytes replaced. The result keeps
///   each stream's first 64 MiB, as the sandbox does, and drops the rest;
///   the child is still read to its end. Streamed output
///   ([`Workspace::shell_streaming`]) is handed over whole. A panic in the
///   caller's `on_output` stops its calls, never the command: the pipes are
///   still read to their end, and the panic reaches the caller once the call
///   has ended, as it does over the sandbox.
///
/// [`Workspace::prompt_note`] is empty: the real world needs no explaining.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
///
/// use haest_core::{
///     ChildEnv,
///     workspace::{ExecOptions, Workspace},
/// };
/// use haest_workspace::RealWorkspace;
///
/// # #[tokio::main]
/// # async fn main() {
/// // The children see this PATH and no other variable of the host's.
/// let env = ChildEnv::new([("PATH".to_string(), "/usr/bin:/bin".to_string())]);
/// let ws = RealWorkspace::new(env);
/// let opts = ExecOptions::new(std::env::temp_dir(), Duration::from_secs(10));
/// let r = ws.shell("echo \"HOME is [$HOME]\"", opts.clone()).await;
/// assert_eq!(r.stdout, "HOME is []\n");
///
/// let r = ws.run(&["no-such-program".to_string()], opts).await;
/// assert_eq!(r.exit_code, 127);
/// # }
/// ```
///
/// [`Workspace`]: haest_core::workspace::Workspace
/// [`Fs::write_whole`]: haest_core::fs::Fs::write_whole
/// [`Workspace::shell`]: haest_core::workspace::Workspace::shell
/// [`Workspace::run`]: haest_core::workspace::Workspace::run
/// [`Workspace::prompt_note`]: haest_core::workspace::Workspace::prompt_note
/// [`ExecResult::timed_out`]: haest_core::workspace::ExecResult::timed_out
#[derive(Debug)]
pub struct RealWorkspace {
    fs: FsRef,
    env: ChildEnv,
    job_wrapper: Option<JobWrapper>,
}

impl RealWorkspace {
    /// The real disk through a fresh [`RealFs`]; every child process gets `env`
    /// and nothing else.
    pub fn new(env: ChildEnv) -> Self {
        Self {
            fs: FsRef::new(RealFs),
            env,
            job_wrapper: None,
        }
    }

    /// EXPERIMENTAL: jobs detach ([`Workspace::detach`]), each run under
    /// `wrapper`: a program that serves [`run_job_wrapper`] (the `haest`
    /// command names its own binary, as `haest --job-wrapper`). Without it the
    /// workspace detaches nothing, and a durable run's job runs on pipes.
    /// Name the program by a path that stays valid while haest runs (an
    /// absolute one): a job is started in its own cwd.
    ///
    /// [`Workspace::detach`]: haest_core::workspace::Workspace::detach
    #[must_use]
    pub fn with_job_wrapper(self, wrapper: JobWrapper) -> Self {
        Self {
            job_wrapper: Some(wrapper),
            ..self
        }
    }

    /// [`Workspace::shell`] with `stdin` as the command's standard input:
    /// written whole, then closed. A command that exits without reading it
    /// all ends as it would without it.
    ///
    /// For a host's own commands that read what it hands them, a hook given
    /// its event as JSON (haest-bridges' `ShellHook`). The workspace trait
    /// has no input: a tool's command reads none.
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use haest_core::{ChildEnv, workspace::ExecOptions};
    /// use haest_workspace::RealWorkspace;
    ///
    /// # #[tokio::main]
    /// # async fn main() {
    /// let ws = RealWorkspace::new(ChildEnv::default());
    /// let opts = ExecOptions::new(std::env::temp_dir(), Duration::from_secs(10));
    /// let r = ws.shell_with_stdin("read -r line; echo \"got $line\"", "hello\n", opts).await;
    /// assert_eq!(r.stdout, "got hello\n");
    /// # }
    /// ```
    pub async fn shell_with_stdin(
        &self,
        command: &str,
        stdin: impl Into<Vec<u8>>,
        opts: ExecOptions,
    ) -> ExecResult {
        self.bash(command, opts, None, Some(stdin.into())).await
    }

    /// `program args...`, found on the handed env's `PATH`.
    async fn spawn(
        &self,
        program: &str,
        args: &[String],
        opts: ExecOptions,
        stream: Option<OutputChunks>,
        stdin: Option<Vec<u8>>,
    ) -> ExecResult {
        match exec::which(program, &opts.cwd, &self.env) {
            Some(bin) => exec::spawn_collect(&bin, args, opts, stream, &self.env, stdin).await,
            None => ExecResult {
                stderr: format!("{program}: command not found"),
                exit_code: EXIT_NOT_FOUND,
                ..Default::default()
            },
        }
    }

    async fn bash(
        &self,
        command: &str,
        opts: ExecOptions,
        stream: Option<OutputChunks>,
        stdin: Option<Vec<u8>>,
    ) -> ExecResult {
        let args = ["-c".to_string(), command.to_string()];
        self.spawn("bash", &args, opts, stream, stdin).await
    }
}

#[async_trait]
impl Workspace for RealWorkspace {
    fn mode(&self) -> WorkspaceMode {
        WorkspaceMode::Real
    }

    fn fs(&self) -> FsRef {
        self.fs.clone()
    }

    async fn shell(&self, command: &str, opts: ExecOptions) -> ExecResult {
        self.bash(command, opts, None, None).await
    }

    /// The output streams straight from the pipes, nothing is kept: a
    /// background job's dev server may print for hours. A panic in
    /// `on_output` goes on once the call has ended; it hears nothing more.
    async fn shell_streaming(
        &self,
        command: &str,
        opts: ExecOptions,
        on_output: OutputChunks,
    ) -> ExecResult {
        self.bash(command, opts, Some(on_output), None).await
    }

    async fn run(&self, argv: &[String], opts: ExecOptions) -> ExecResult {
        match argv.split_first() {
            Some((program, args)) => self.spawn(program, args, opts, None, None).await,
            None => crate::no_command(),
        }
    }

    fn prompt_note(&self) -> String {
        String::new()
    }

    /// EXPERIMENTAL: jobs that outlive this process, for a durable run:
    /// output appended to a file, the exit code written as the job ends,
    /// what it left in its group killed then, and a watchdog that kills the
    /// group once nothing renewed its lease for the lease's time. A job is
    /// found again by its pid and the time its process started, so a pid the
    /// OS gave another process since is never signalled. Only with a job
    /// wrapper ([`with_job_wrapper`](RealWorkspace::with_job_wrapper)), on
    /// macOS and Linux (with `/proc`): elsewhere this is None, and a
    /// durable run's job runs on pipes.
    fn detach(&self) -> Option<DetachRef> {
        let wrapper = self.job_wrapper.clone()?;
        process::knows_starts().then(|| {
            DetachRef::new(detach::RealDetach {
                env: self.env.clone(),
                wrapper,
                cap: detach::OUTPUT_CAP,
                lock_tries: job::LOCK_TRIES,
            })
        })
    }
}
