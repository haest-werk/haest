//! What the agent works in: [`World`] and the pieces built from it.

use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use haest_code::sandbox_commands_with;
use haest_core::{
    ChildEnv, ShutWorkspace, WorkspaceMode, WorkspaceRef,
    error::report,
    fs::{Fs, FsRef, ensure_dir},
    remedy::Remedies,
};
use haest_mcp::{McpHub, McpServerConfig, McpTransport};
use haest_settings::Settings;
use haest_tools::{InboxRef, JobHub};
use haest_workspace::{
    JobWrapper, OpenSandboxError, RealFs, RealWorkspace, SandboxMounts, SandboxWorkspace,
};

use crate::{RuntimeHooks, caps::sandbox_caps};

/// Where the agent's files are and whether it may start real processes.
///
/// [`build`](fn@crate::build) makes what the agent works in from it: the
/// workspace (the sandbox by default, with `js` in its shell), background
/// jobs (Bash in the real workspace only; [`kill_jobs`] ends them) and the
/// MCP servers the host listed.
///
/// Two worlds: the real disk ([`World::disk`]) or the host's own files
/// ([`World::files`]).
///
/// ```
/// use haest_core::{ChildEnv, fs::MemFs};
/// use haest_runtime::World;
///
/// # fn main() -> Result<(), std::env::VarError> {
/// // The real disk; what haest starts gets PATH and nothing else.
/// let disk = World::disk(ChildEnv::new([("PATH", std::env::var("PATH")?)]));
/// assert!(disk.starts_processes());
/// assert!(disk.child_env().is_some_and(|env| env.get("PATH").is_some()));
///
/// // The host's own files; haest starts no process at all.
/// let own = World::files(MemFs::new());
/// assert!(!own.starts_processes());
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct World {
    /// Everything is read from and written to it.
    fs: FsRef,
    /// The environment of every process haest starts; None = it starts none.
    child_env: Option<ChildEnv>,
    /// What a durable run's job runs under; None = no job detaches.
    job_wrapper: Option<JobWrapper>,
}

impl World {
    /// The real disk: sessions, skills and instruction files are read and
    /// written there, `workspace = real` edits it, the sandbox overlays it.
    /// Every process haest starts (real bash, a background job, a stdio MCP
    /// server) gets `child_env` and nothing else of the host's environment,
    /// with the variables the host passes on purpose on top
    /// ([`RuntimeInputs::with_passed_env`](crate::RuntimeInputs::with_passed_env)).
    pub fn disk(child_env: ChildEnv) -> Self {
        Self {
            fs: FsRef::new(RealFs),
            child_env: Some(child_env),
            job_wrapper: None,
        }
    }

    /// The host's own files: everything haest reads and writes goes through
    /// `fs` (the file system itself, or an `Arc` of one the host shares), the
    /// sandbox runs over it, and no real process starts (no real workspace,
    /// no background jobs, no stdio MCP server).
    pub fn files(fs: impl Into<FsRef>) -> Self {
        Self {
            fs: fs.into(),
            child_env: None,
            job_wrapper: None,
        }
    }

    /// EXPERIMENTAL: a durable run's background jobs detach from haest
    /// and outlive it, each run under `wrapper`
    /// ([`RealWorkspace::with_job_wrapper`]). Without it they run on pipes
    /// and die with haest. Only the real workspace on the disk detaches.
    #[must_use]
    pub fn with_job_wrapper(self, wrapper: JobWrapper) -> Self {
        Self {
            job_wrapper: Some(wrapper),
            ..self
        }
    }

    /// The [`Fs`] everything is read from and written to: the real disk's
    /// ([`RealFs`]) or the host's own.
    pub fn fs(&self) -> &FsRef {
        &self.fs
    }

    /// The environment the disk was made with ([`World::disk`]); None for
    /// the host's own files. A process haest starts gets it with the
    /// variables the host passes on purpose on top.
    pub fn child_env(&self) -> Option<&ChildEnv> {
        self.child_env.as_ref()
    }

    /// Whether haest may start real processes here (real bash, background
    /// jobs, a stdio MCP server): on the disk only.
    pub fn starts_processes(&self) -> bool {
        self.child_env.is_some()
    }

    /// The environment of a process haest starts: [`child_env`](Self::child_env)
    /// with `passed_env` on top. None = it starts none.
    pub(crate) fn child_env_with(&self, passed_env: &ChildEnv) -> Option<ChildEnv> {
        Some(self.child_env.as_ref()?.overlaid(passed_env))
    }
}

/// How long haest waits at exit for killed jobs to be gone.
const KILL_WAIT: Duration = Duration::from_secs(3);

/// The background-job hub, when the settings let Bash leave jobs running: the
/// `bash` tool on, in the real workspace (the sandbox has no real processes to
/// leave running). A job that exits on its own tells main through `inbox`.
pub(crate) fn jobs_for(s: &Settings, inbox: impl Into<InboxRef>) -> Option<JobHub> {
    let real_bash = s.workspace == WorkspaceMode::Real && s.tools.bash;
    real_bash.then(|| JobHub::new(inbox))
}

/// Kill every running job and wait until each one's process group is gone
/// (a job's task does the kill; the runtime must not shut down first).
/// Returns how many were killed.
///
/// Waits at most 3 seconds; a job still alive by then is left. Call it before
/// the host exits, or a job outlives it.
pub async fn kill_jobs(jobs: &JobHub) -> usize {
    let ids: Vec<String> = jobs.running().into_iter().map(|j| j.id).collect();
    jobs.kill_all();
    wait_killed(jobs, &ids).await;
    ids.len()
}

/// EXPERIMENTAL: the end of a host whose durable turn is not over (it was
/// suspended, or it waits): a durable turn's background jobs are let go, to
/// run on for the session's resume (or until their lease runs out:
/// haest-tools' [`JOB_LEASE`](haest_tools::JOB_LEASE)), and every other job
/// is killed and waited for, as [`kill_jobs`] does. Returns how many were
/// let go.
pub async fn release_jobs(jobs: &JobHub) -> usize {
    let ids: Vec<String> = jobs.running().into_iter().map(|j| j.id).collect();
    let released = jobs.release_all();
    wait_killed(jobs, &ids).await;
    released.len()
}

/// Wait, at most [`KILL_WAIT`], until each job of `ids` that is still the
/// hub's has its exit code, and no watch of a durable run's job runs on
/// (one holds its run's recorder, and so the session file, until it ends).
async fn wait_killed(jobs: &JobHub, ids: &[String]) {
    let alive = |id: &String| jobs.get(id).is_some_and(|j| j.exit_code.is_none());
    let deadline = Instant::now() + KILL_WAIT;
    while (ids.iter().any(alive) || jobs.watching() > 0) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Why the workspace the settings pick could not open
/// ([`BuildError::Workspace`](crate::BuildError::Workspace)).
///
/// A `match` on it has a `_` arm: haest may add a cause in a minor release.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WorkspaceError {
    /// `workspace = real` in a [`World::files`]: the real workspace edits the
    /// real disk, and this host hands haest its own files.
    #[error("workspace = real needs the real disk; this host hands haest its own files")]
    RealNeedsDisk,
    /// EXPERIMENTAL: the `durable` setting with `workspace = sandbox` on the
    /// disk. A durable turn goes on after a restart, and the sandbox keeps
    /// its edits in memory: the resumed turn would not find what it wrote.
    #[error(
        "durable turns need edits that outlast the process, and the sandbox keeps its edits in memory (a resumed turn would not find them): use workspace = real"
    )]
    DurableSandbox,
    /// The spill dir could not be made, or made private.
    #[error("creating the spill dir {}", path.display())]
    SpillDir {
        /// The spill dir.
        path: PathBuf,
        /// What making it hit.
        #[source]
        source: io::Error,
    },
    /// The sandbox did not open over the cwd and its mounts: the error names
    /// the dir.
    #[error(transparent)]
    Sandbox(#[from] OpenSandboxError),
}

/// The spill dir on the disk, made private (0700) as the session dir is:
/// spilled output is file contents and command output, and the model's
/// history file is the conversation.
pub(crate) async fn private_spill_dir(fs: &dyn Fs, spill: &Path) -> Result<(), WorkspaceError> {
    let made = async {
        ensure_dir(fs, spill).await?;
        fs.chmod(spill, 0o700).await
    };
    made.await.map_err(|source| WorkspaceError::SpillDir {
        path: spill.to_path_buf(),
        source,
    })
}

/// The `workspace` setting's workspace in this world. The disk's sandbox
/// mounts the skill dirs outside the project (read-only; `SkillScanRoots::dirs`
/// of the `skills` setting's roots) and the spill dir (read-write); a skill
/// dir inside the project is the overlay's like any project file. A host's Fs
/// is the sandbox's whole world. On the disk the spill dir is made first, private. `passed_env` (the
/// variables the host passes on purpose) reaches the shell either way: the
/// sandbox's alone, real bash's over `child_env`. The sandbox tells the model
/// how the human applies its edits with `remedies`. `workspace = shut` is a
/// workspace with no files and no shell, in any world.
///
/// # Errors
///
/// A [`WorkspaceError`]: `workspace = real` in a [`World::files`] (the real
/// workspace needs the real disk), a spill dir that cannot be made, a sandbox
/// that cannot open.
pub(crate) async fn workspace_for(
    s: &Settings,
    world: &World,
    passed_env: &ChildEnv,
    skill_dirs: &[PathBuf],
    spill: &Path,
    remedies: Remedies,
) -> Result<WorkspaceRef, WorkspaceError> {
    let fs = world.fs();
    let ws = match (s.workspace, world.child_env_with(passed_env)) {
        (WorkspaceMode::Real, Some(env)) => {
            private_spill_dir(fs.as_ref(), spill).await?;
            let real = RealWorkspace::new(env);
            return Ok(match world.job_wrapper.clone() {
                Some(wrapper) => real.with_job_wrapper(wrapper),
                None => real,
            }
            .into());
        }
        (WorkspaceMode::Real, None) => return Err(WorkspaceError::RealNeedsDisk),
        (WorkspaceMode::Sandbox, None) => SandboxWorkspace::over(fs.clone()),
        // Durable turns are kept only with the feature; without it the
        // setting is said and ignored, and the sandbox is what it always was.
        (WorkspaceMode::Sandbox, Some(_)) if cfg!(feature = "durable") && s.durable => {
            return Err(WorkspaceError::DurableSandbox);
        }
        (WorkspaceMode::Sandbox, Some(_)) => {
            // The spill dir is mounted read-write, so the path in a spill notice is real.
            private_spill_dir(fs.as_ref(), spill).await?;
            let mut mounts = SandboxMounts::new(&s.cwd).with_writable(spill);
            // A skill dir in the project is the project's: the overlay holds
            // it, so the model can edit it and the edit is a change to review.
            for dir in skill_dirs.iter().filter(|d| !d.starts_with(&s.cwd)) {
                if fs.exists(dir).await {
                    mounts = mounts.with_readable(dir.clone());
                }
            }
            SandboxWorkspace::open(mounts).await?
        }
        // `shut`, and a mode added later until it is named here: no files,
        // no shell.
        _ => return Ok(ShutWorkspace.into()),
    };
    // A shell call runs as long as Bash may ask for: `bash_max` raised is
    // raised in the sandbox too.
    let ws = ws
        .with_env(passed_env.clone())
        .with_remedies(remedies)
        .with_max_timeout(s.timeouts.bash_ceiling())
        .with_commands(sandbox_commands_with(sandbox_caps(s)));
    Ok(ws.into())
}

/// Whether `world` starts `server`: an HTTP one always, a stdio one (a real
/// process) only where haest starts processes ([`World::starts_processes`]).
pub(crate) fn starts(world: &World, server: &McpServerConfig) -> bool {
    world.starts_processes() || !matches!(server.transport, McpTransport::Stdio(_))
}

/// The MCP servers the host listed, started. A stdio server is a real
/// process: in a world without them it is skipped ([`starts`]), and the
/// host is told.
///
/// Every server starts at once; one that fails is a [`warn`](RuntimeHooks::warn), and
/// the hub holds the rest. A stdio server's process gets the world's
/// `child_env` with `passed_env` over it, then its own `env`. With `debug` on,
/// each server's line (how many tools, or why it failed) goes to the
/// [`Ui::debug`](crate::Ui::debug).
pub(crate) async fn connect_mcp(
    hooks: &RuntimeHooks,
    world: &World,
    passed_env: &ChildEnv,
    servers: Vec<McpServerConfig>,
) -> McpHub {
    let t = &hooks.settings().timeouts;
    let hub = McpHub::new()
        .with_connect_timeout(t.mcp_connect)
        .with_call_timeout(t.mcp_call);
    let Some(child_env) = world.child_env_with(passed_env) else {
        let (http, stdio): (Vec<_>, Vec<_>) = servers.into_iter().partition(|s| starts(world, s));
        for s in &stdio {
            hooks.warn(&format!(
                "MCP server {} not started: a stdio server is a real process, and this host hands haest its own files.",
                s.name
            ));
        }
        return start(hooks, hub, http).await;
    };
    start(hooks, hub.with_env(child_env), servers).await
}

async fn start(hooks: &RuntimeHooks, hub: McpHub, servers: Vec<McpServerConfig>) -> McpHub {
    if servers.is_empty() {
        return hub;
    }
    let hub = if hooks.settings().debug {
        let ui = hooks.ui().clone();
        hub.with_log(move |m| ui.debug(m))
    } else {
        hub
    };
    hub.connect(&servers).await;
    for f in hub.failures() {
        let why = report(f.error());
        hooks.warn(&format!("MCP server {} did not start: {why}", f.name()));
    }
    hub
}

#[cfg(test)]
mod tests;
