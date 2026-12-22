//! The git commands behind the worktrees. All but [`Worktrees::git`] are
//! called with the table of who works where locked.

use std::path::{Path, PathBuf};

use haest_core::workspace::ExecOptions;
use tokio_util::sync::CancellationToken;

use super::{GIT_TIMEOUT, Worktrees, branch_of, home_of};

/// What git has in a worktree while a rebase, a merge or the like is under
/// way: a rebase may hold changes `git status` does not name.
const UNDER_WAY: [&str; 6] = [
    "rebase-merge",
    "rebase-apply",
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "BISECT_LOG",
];

impl Worktrees {
    /// What `git args` prints in `at`, or why it failed.
    pub(super) async fn git(
        &self,
        at: &Path,
        args: &[&str],
        cancel: &CancellationToken,
    ) -> Result<String, String> {
        let argv: Vec<String> = ["git"]
            .iter()
            .chain(args)
            .map(ToString::to_string)
            .collect();
        let opts = ExecOptions::new(at, GIT_TIMEOUT).with_cancel(cancel.clone());
        let ran = self.0.workspace.run(&argv, opts).await;
        if ran.exit_code == 0 {
            return Ok(ran.stdout.trim_end().to_owned());
        }
        let said = ran.stderr.trim();
        Err(match said {
            "" => format!("git ended with exit code {}", ran.exit_code),
            said => said.lines().last().unwrap_or(said).to_owned(),
        })
    }

    /// The repository's own directory: haest's worktrees go there, for one
    /// inside another goes with it. A submodule's is its git directory.
    pub(super) async fn main_of(
        &self,
        repo: &Path,
        cancel: &CancellationToken,
    ) -> Result<PathBuf, String> {
        let all = self.worktrees(repo, cancel).await?;
        (all.into_iter().next()).ok_or_else(|| "git lists no worktree".to_owned())
    }

    /// Every worktree of the repository at `at`, the main one first.
    async fn worktrees(
        &self,
        at: &Path,
        cancel: &CancellationToken,
    ) -> Result<Vec<PathBuf>, String> {
        let list = ["worktree", "list", "--porcelain"];
        let list = self.git(at, &list, cancel).await?;
        let paths = list.lines().filter_map(|l| l.strip_prefix("worktree "));
        Ok(paths.map(PathBuf::from).collect())
    }

    /// Whether `repo` has `branch`.
    pub(super) async fn has_branch(
        &self,
        repo: &Path,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, String> {
        let find = ["for-each-ref", &format!("refs/heads/{branch}")];
        Ok(!self.git(repo, &find, cancel).await?.is_empty())
    }

    /// Make the worktree `top`, which is not there, on its branch: a new one
    /// from the commit `from` is on, unless there is one. What it made
    /// itself it takes back when it fails, nothing else.
    pub(super) async fn add(
        &self,
        from: &Path,
        top: &Path,
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        let (branch, path) = (branch_of(top), top.to_string_lossy());
        // Not a turn's to cut off.
        let always = &CancellationToken::new();
        let made = !self.has_branch(from, &branch, cancel).await?;
        if made {
            let head = self.git(from, &["rev-parse", "HEAD"], cancel).await?;
            // Fails when someone else made it meanwhile.
            (self.git(from, &["branch", "--no-track", &branch, &head], always)).await?;
            let base = ["config", &base_of(&branch), &head];
            let _ = self.git(from, &base, always).await;
        }
        let add = ["worktree", "add", &path, &branch];
        if let Err(why) = self.git(from, &add, cancel).await {
            // Nobody has worked in it yet. Twice forced: git locks one it
            // is making.
            let remove = ["worktree", "remove", "-f", "-f", &path];
            let _ = self.git(home_of(top), &remove, always).await;
            if made {
                let delete = ["branch", "-D", &branch];
                let _ = self.git(home_of(top), &delete, always).await;
            }
            return Err(why);
        }
        self.lock(top).await;
        Ok(())
    }

    /// So nobody's `git worktree remove` takes `top` from under its agent.
    pub(super) async fn lock(&self, top: &Path) {
        let path = top.to_string_lossy();
        let lock = ["worktree", "lock", "--reason", "haest works in it", &path];
        let _ = (self.git(home_of(top), &lock, &CancellationToken::new())).await;
    }

    /// Nobody works in `top` any more: it is removed with its branch when
    /// nothing in it would be lost. Else, or when git does not say, it is
    /// the human's now: why it is kept.
    pub(super) async fn settle(&self, top: &Path) -> Option<String> {
        // Not a turn's to cut off.
        let cancel = &CancellationToken::new();
        let (home, path) = (home_of(top), top.to_string_lossy());
        let branch = branch_of(top);
        let _ = (self.git(home, &["worktree", "unlock", &path], cancel)).await;
        if !self.0.workspace.fs().exists(top).await {
            // Never made, or removed by hand. Not forced: a branch with
            // commits of its own stays.
            self.forget(top, cancel).await;
            let _ = (self.git(home, &["branch", "-d", &branch], cancel)).await;
            return None;
        }
        let at = ["rev-parse", &format!("refs/heads/{branch}")];
        let before = self.git(home, &at, cancel).await;
        match self.holds(top, cancel).await {
            Ok(None) => {}
            Ok(Some(what)) => return Some(what.to_owned()),
            Err(why) => return Some(format!("git could not say what is in it: {why}")),
        }
        // Never forced: git looks once more.
        let removed = self.git(home, &["worktree", "remove", &path], cancel).await;
        if let Err(why) = removed {
            return Some(format!("it could not be removed: {why}"));
        }
        // Somebody else may have committed to it since.
        if before.is_ok() && self.git(home, &at, cancel).await == before {
            let _ = (self.git(home, &["branch", "-D", &branch], cancel)).await;
        }
        None
    }

    /// Git is to forget the worktree `top`, whose directory is gone. Never
    /// `git worktree prune`: that forgets the human's too, one on a disk
    /// that is not there now.
    pub(super) async fn forget(&self, top: &Path, cancel: &CancellationToken) {
        let path = top.to_string_lossy();
        for args in [["worktree", "unlock", &path], ["worktree", "remove", &path]] {
            let _ = self.git(home_of(top), &args, cancel).await;
        }
    }

    /// What would be lost with `top`.
    async fn holds(
        &self,
        top: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<&'static str>, String> {
        let args = UNDER_WAY.iter().flat_map(|name| ["--git-path", name]);
        let args: Vec<&str> = ["rev-parse"].into_iter().chain(args).collect();
        for path in self.git(top, &args, cancel).await?.lines() {
            if self.0.workspace.fs().exists(&top.join(path)).await {
                return Ok(Some("a rebase, a merge or the like is under way in it"));
            }
        }
        // Status says nothing of one in a directory git ignores.
        let all = self.worktrees(top, cancel).await?;
        if all.iter().any(|one| one != top && one.starts_with(top)) {
            return Ok(Some("another git worktree is inside it"));
        }
        let status = ["status", "--porcelain", "--untracked-files=normal"];
        let changed = !self.git(top, &status, cancel).await?.is_empty();
        // What it started from is no work of its own, and another agent's
        // branch, made from its commits, is no place they are kept in.
        let branch = branch_of(top);
        let base = self.git(top, &["config", &base_of(&branch)], cancel).await;
        let mut new = vec!["rev-list", "-n1", "HEAD", &branch, "--not"];
        new.extend(base.as_deref());
        new.extend(["--exclude=haest/*", "--branches", "--tags", "--remotes"]);
        let committed = !self.git(top, &new, cancel).await?.is_empty();
        Ok(match (changed, committed) {
            (false, false) => None,
            (true, false) => Some("it has changes that are not committed"),
            (false, true) => Some("it has commits of its own"),
            (true, true) => Some("it has commits of its own, and changes that are not committed"),
        })
    }
}

/// The git setting that has the commit `branch` was made from. It goes with
/// the branch.
fn base_of(branch: &str) -> String {
    format!("branch.{branch}.haestBase")
}
