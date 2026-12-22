//! Whose a worktree is: the lock file each has while a conversation looks
//! after it, and what becomes of one nobody does.

use std::{
    collections::HashMap,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use haest_core::fs::FsLock;
use haest_tools::JobHub;
use tokio_util::sync::CancellationToken;

use super::{Worktrees, branch_of};

/// The worktrees a conversation looks after, by their top directory.
pub(super) type Kept = HashMap<PathBuf, Looked>;

/// A worktree this conversation looks after.
pub(super) struct Looked {
    /// How many agents work in it now; none while only a job does.
    pub(super) agents: usize,
    /// Its lock file; None where the file system has no locks.
    held: Option<FsLock>,
}

/// The file held while the worktree `top` is looked after.
fn lock_of(top: &Path) -> PathBuf {
    let mut path = top.as_os_str().to_owned();
    path.push(".lock");
    path.into()
}

impl Worktrees {
    /// `top` is this conversation's to look after from now on.
    pub(super) async fn look_after(&self, top: &Path, kept: &mut Kept) -> Result<(), String> {
        let held = self.0.workspace.fs().try_lock(&lock_of(top)).await;
        let held = held.map_err(|e| match e.kind() {
            ErrorKind::WouldBlock => {
                format!("another haest looks after the worktree {}", top.display())
            }
            _ => format!("{} could not be locked: {e}", lock_of(top).display()),
        })?;
        kept.insert(top.to_path_buf(), Looked { agents: 0, held });
        Ok(())
    }

    /// `top` is gone, or the human's from now on.
    pub(super) async fn let_go(&self, top: &Path, kept: &mut Kept) {
        // While it is held, so nobody takes the file on its way out.
        let _ = self.0.workspace.fs().remove(&lock_of(top)).await;
        kept.remove(top);
    }

    /// Whether a background job runs in `top`.
    pub(super) fn jobs_in(&self, top: &Path) -> bool {
        let jobs = self.0.jobs.as_ref().map(JobHub::running);
        jobs.is_some_and(|jobs| jobs.iter().any(|job| job.cwd.starts_with(top)))
    }

    /// Remove the worktrees in `dir` nobody looks after any more, and the
    /// ones a job kept whose job has ended, and tell the human of each that
    /// holds work.
    pub(super) async fn clear_up(&self, dir: &Path, kept: &mut Kept, cancel: &CancellationToken) {
        let entries = self.0.workspace.fs().read_dir(dir).await;
        for entry in entries.unwrap_or_default() {
            let Some(name) = entry.name.strip_suffix(".lock") else {
                continue;
            };
            let top = dir.join(name);
            // Let go of since the look at the directory: the human's now. A
            // durable job of this conversation may outlive a process.
            let there = self.0.workspace.fs().exists(&lock_of(&top)).await;
            if !there || cancel.is_cancelled() || self.jobs_in(&top) {
                continue;
            }
            let agents = kept.get(&top).map(|looked| looked.agents);
            let ours = match agents {
                Some(agents) => agents == 0,
                None => self.look_after(&top, kept).await.is_ok(),
            };
            if !ours {
                continue;
            }
            if kept.get(&top).is_some_and(|looked| looked.held.is_none()) {
                // No locks here: whether somebody works in it is not known.
                kept.remove(&top);
                continue;
            }
            if let Some(why) = self.settle(&top).await {
                self.0.hooks.warn(&format!(
                    "An earlier subagent left work in the git worktree {}, branch {} ({why}).",
                    top.display(),
                    branch_of(&top),
                ));
            }
            self.let_go(&top, kept).await;
        }
    }
}
