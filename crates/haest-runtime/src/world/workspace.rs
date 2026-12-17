//! The workspace the `workspace` setting picks, in a [`World`].

use std::path::{Path, PathBuf};

use haest_code::sandbox_commands_with;
use haest_core::{
    ChildEnv, ShutWorkspace, WorkspaceMode, WorkspaceRef,
    fs::{Fs, ensure_dir},
    remedy::Remedies,
};
use haest_settings::Settings;
use haest_workspace::{RealWorkspace, SandboxMounts, SandboxWorkspace};

use super::{WorkspaceError, World};
use crate::caps::sandbox_caps;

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
