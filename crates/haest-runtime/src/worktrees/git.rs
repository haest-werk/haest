//! The git commands behind the worktrees. All but [`Worktrees::git`] are
//! called with the table of who works where locked.

use std::path::{Path, PathBuf};

use haest_core::workspace::ExecOptions;
use tokio_util::sync::CancellationToken;

use super::{DIR, GIT_TIMEOUT, Worktrees, branch_of, home_of};

/// Why haest's worktrees are locked: this and the process that looks after
/// them.
const LOCKED_BY: &str = "haest, process ";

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

    /// Whether `repo` has `branch`.
    pub(super) async fn has_branch(
        &self,
        repo: &Path,
        branch: &str,
        cancel: &CancellationToken,
    ) -> bool {
        let name = format!("refs/heads/{branch}");
        let args = ["show-ref", "--verify", "--quiet", &name];
        self.git(repo, &args, cancel).await.is_ok()
    }

    /// Make the worktree `top`, locked, on its branch: a new one from the
    /// commit `from` is on, unless it is there.
    pub(super) async fn add(
        &self,
        from: &Path,
        top: &Path,
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        let (branch, path) = (branch_of(top), top.to_string_lossy().into_owned());
        let on: &[&str] = if self.has_branch(from, &branch, cancel).await {
            &[&path, &branch]
        } else {
            &["-b", &branch, &path, "HEAD"]
        };
        let add = [&["worktree", "add"], on].concat();
        self.git(from, &add, cancel).await?;
        self.lock(top, cancel).await;
        Ok(())
    }

    /// `top` is this process's to look after. Locked by one that is gone, it
    /// is this one's from now on.
    pub(super) async fn lock(&self, top: &Path, cancel: &CancellationToken) {
        let path = top.to_string_lossy();
        let why = format!("{LOCKED_BY}{}", std::process::id());
        self.unlock(top, cancel).await;
        let lock = ["worktree", "lock", "--reason", &why, &path];
        let _ = self.git(home_of(top), &lock, cancel).await;
    }

    async fn unlock(&self, top: &Path, cancel: &CancellationToken) {
        let path = top.to_string_lossy();
        let unlock = ["worktree", "unlock", &path];
        let _ = self.git(home_of(top), &unlock, cancel).await;
    }

    /// Nobody works in `top` any more: it is removed with its branch when
    /// all in it is in another branch, a tag or a remote. Else, or when git
    /// does not say, it is the human's now: why it is kept.
    pub(super) async fn settle(&self, top: &Path) -> Option<String> {
        // Not a turn's to cut off.
        let cancel = &CancellationToken::new();
        self.unlock(top, cancel).await;
        let why = match self.holds(top, cancel).await {
            Ok(None) => match self.remove(top, cancel).await {
                Ok(()) => return None,
                Err(why) => format!("it could not be removed: {why}"),
            },
            Ok(Some(what)) => what.to_owned(),
            Err(why) => format!("git could not say what is in it: {why}"),
        };
        Some(why)
    }

    /// What would be lost with `top`.
    async fn holds(
        &self,
        top: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<&'static str>, String> {
        let status = ["status", "--porcelain", "--untracked-files=normal"];
        let changed = !self.git(top, &status, cancel).await?.is_empty();
        let branch = branch_of(top);
        // Its own branch is no other place its commits are in.
        let but_own = format!("--exclude={branch}");
        let new = [
            "rev-list",
            "-n1",
            "HEAD",
            &branch,
            "--not",
            &but_own,
            "--branches",
            "--tags",
            "--remotes",
        ];
        let committed = !self.git(top, &new, cancel).await?.is_empty();
        Ok(match (changed, committed) {
            (false, false) => None,
            (true, false) => Some("it has changes that are not committed"),
            (false, true) => Some("it has commits of its own"),
            (true, true) => Some("it has commits of its own, and changes that are not committed"),
        })
    }

    async fn remove(&self, top: &Path, cancel: &CancellationToken) -> Result<(), String> {
        let (home, path) = (home_of(top), top.to_string_lossy());
        // Never forced: git looks once more.
        self.git(home, &["worktree", "remove", &path], cancel)
            .await?;
        let _ = self
            .git(home, &["branch", "-D", &branch_of(top)], cancel)
            .await;
        Ok(())
    }

    /// Take back the worktree `top` that was only half made.
    pub(super) async fn discard(&self, top: &Path) {
        let (home, path) = (home_of(top), top.to_string_lossy());
        // Not a turn's to cut off. Twice forced: git locks one it makes.
        let cancel = &CancellationToken::new();
        let remove = ["worktree", "remove", "--force", "--force", &path];
        let _ = self.git(home, &remove, cancel).await;
        let _ = self
            .git(home, &["branch", "-D", &branch_of(top)], cancel)
            .await;
    }

    /// haest's worktrees of the repository at `at` whose process is gone.
    pub(super) async fn abandoned(&self, at: &Path, cancel: &CancellationToken) -> Vec<PathBuf> {
        let list = ["worktree", "list", "--porcelain"];
        let list = self.git(at, &list, cancel).await.unwrap_or_default();
        let mut gone = Vec::new();
        for (top, process) in looked_after(&list) {
            if process != std::process::id() && !self.lives(process, cancel).await {
                gone.push(top);
            }
        }
        gone
    }

    async fn lives(&self, process: u32, cancel: &CancellationToken) -> bool {
        let argv = ["ps", "-p", &process.to_string()].map(str::to_owned);
        let opts = ExecOptions::new("/", GIT_TIMEOUT).with_cancel(cancel.clone());
        // Not known is not gone.
        self.0.workspace.run(&argv, opts).await.exit_code != 1
    }
}

/// The worktrees in what `git worktree list --porcelain` printed that a
/// haest locked, each with its process.
fn looked_after(list: &str) -> Vec<(PathBuf, u32)> {
    let one = |of: &str| {
        let line = |start: &str| of.lines().find_map(|line| line.strip_prefix(start));
        let top = PathBuf::from(line("worktree ")?);
        let process = line("locked ")?.strip_prefix(LOCKED_BY)?.parse().ok()?;
        let ours = top.parent().is_some_and(|dir| dir.ends_with(DIR));
        ours.then_some((top, process))
    };
    list.split("\n\n").filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_a_haest_locked_is_haests_to_clear_up() {
        let list = "worktree /p\nHEAD a\nbranch refs/heads/main\n\n\
            worktree /p/.haest/worktrees/s-a\nHEAD a\nbranch refs/heads/haest/s-a\nlocked haest, process 7\n\n\
            worktree /p/.haest/worktrees/s-b\nHEAD a\nbranch refs/heads/haest/s-b\n\n\
            worktree /p/.haest/worktrees/s-c\nHEAD a\ndetached\nlocked on a stick\n\n\
            worktree /elsewhere\nHEAD a\ndetached\nlocked haest, process 7\n";
        let top = PathBuf::from("/p/.haest/worktrees/s-a");
        assert_eq!(looked_after(list), [(top, 7)]);
    }
}
