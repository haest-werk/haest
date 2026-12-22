//! `isolation: worktree` (T198): a subagent in a git worktree of its own,
//! `<repository>/.haest/worktrees/<name>` on the branch `haest/<name>`, made
//! from the last commit. The agents it starts work in it too. Once the last
//! agent in one has ended it is removed when nothing in it would be lost,
//! else kept, and the answer says where.
//!
//! While haest looks after a worktree it is locked, with haest's process id
//! as the reason, so nobody's `git worktree prune` takes it. One still
//! locked by a process that is gone was left by a crash: the next isolated
//! subagent, of any conversation, clears it up.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use haest_core::{WorkspaceRef, fs::ensure_dir, workspace::WorkspaceMode};
use haest_tools::{AgentError, Ending, Isolation, JobHub, Left, Member, MemberRun, MemberStart};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::RuntimeHooks;

mod git;

/// Where they are, under the repository's top directory.
const DIR: &str = ".haest/worktrees";

/// One git command: a checkout of a big repository takes its time.
const GIT_TIMEOUT: Duration = Duration::from_secs(300);

/// The conversation's worktrees. A clone is the same ones.
#[derive(Clone)]
pub(crate) struct Worktrees(Arc<Shared>);

struct Shared {
    hooks: RuntimeHooks,
    workspace: WorkspaceRef,
    jobs: Option<JobHub>,
    /// How many agents work in each now. Held across the git commands that
    /// make and remove them, so one never goes while an agent moves in.
    agents: Mutex<HashMap<PathBuf, usize>>,
}

/// A subagent in a worktree.
struct Inside {
    all: Worktrees,
    name: String,
    /// The worktree's top directory.
    top: PathBuf,
    /// Where in it the subagent works.
    cwd: PathBuf,
    /// It was made for it: else it is its starter's, or it goes on there.
    own: bool,
    /// Its caller gets a typed value, which says nothing of a worktree.
    typed: bool,
}

/// The worktree `cwd` is in, when it is one of haest's.
fn top_of(cwd: &Path) -> Option<&Path> {
    cwd.ancestors()
        .find(|dir| dir.parent().is_some_and(|parent| parent.ends_with(DIR)))
}

/// The repository's directory the worktree `top` belongs to.
fn home_of(top: &Path) -> &Path {
    top.ancestors().nth(3).unwrap_or(top)
}

/// The branch the worktree `top` was made on.
fn branch_of(top: &Path) -> String {
    let name = top.file_name().unwrap_or_default().to_string_lossy();
    format!("haest/{name}")
}

/// What a subagent that works in `cwd` is told of it, when it is a worktree;
/// `main` is the conversation's own directory.
pub(crate) fn note(cwd: &Path, main: &Path) -> Option<String> {
    let top = top_of(cwd)?;
    Some(format!(
        "\n\nIt is a git worktree of the project on the branch {}: the files as last committed, and yours to change. Where your task names a path under {}, use the same path under {}, and change nothing outside your worktree. What you leave in it, committed or not, is kept for whoever reads your answer.",
        branch_of(top),
        main.display(),
        cwd.display(),
    ))
}

impl Worktrees {
    pub(crate) fn new(hooks: RuntimeHooks, workspace: WorkspaceRef, jobs: Option<JobHub>) -> Self {
        Self(Arc::new(Shared {
            hooks,
            workspace,
            jobs,
            agents: Mutex::default(),
        }))
    }

    /// The member `start` asks for: in a worktree of its own, in the one its
    /// starter works in or it worked in before, or in none.
    ///
    /// # Errors
    ///
    /// There is no such worktree and none can be made: why.
    pub(crate) async fn member(
        &self,
        start: &MemberStart,
        cancel: &CancellationToken,
    ) -> Result<Member, AgentError> {
        let (isolation, before) = (start.input.isolation, start.cwd.as_deref());
        let joins = before.and_then(top_of);
        if isolation.is_none() && joins.is_none() {
            return Ok(Member::in_process());
        }
        self.real().map_err(AgentError::Refused)?;
        let locked = cancel.run_until_cancelled(self.0.agents.lock()).await;
        let mut agents = locked.ok_or_else(|| AgentError::Refused("it was stopped".into()))?;
        let placed = match (isolation, joins) {
            (None, Some(top)) => (self.again(top, cancel).await)
                .map(|()| (top.to_path_buf(), before.unwrap_or(top).to_path_buf())),
            (Some(Isolation::Worktree), _) => self.make(&start.name, before, cancel).await,
            (other, _) => Err(format!("haest does not know the isolation {other:?}")),
        };
        let (top, mut cwd) = placed.map_err(AgentError::Refused)?;
        // The starter's directory may not be in the last commit.
        if !self.0.workspace.fs().exists(&cwd).await {
            cwd.clone_from(&top);
        }
        *agents.entry(top.clone()).or_default() += 1;
        Ok(Member::new(Inside {
            all: self.clone(),
            name: start.name.clone(),
            own: isolation.is_some(),
            typed: start.input.schema.is_some(),
            top,
            cwd,
        }))
    }

    /// A worktree is one of the real disk.
    pub(crate) fn real(&self) -> Result<(), String> {
        match self.0.workspace.mode() {
            WorkspaceMode::Real => Ok(()),
            mode => Err(format!(
                "isolation: worktree needs `workspace = real`; this conversation's is `{mode}`, where no git worktree can be made"
            )),
        }
    }

    /// The agent `name`'s own new worktree, from the last commit of where
    /// its starter works (`before`, else the conversation's directory): its
    /// top directory, and the starter's own place in it.
    async fn make(
        &self,
        name: &str,
        before: Option<&Path>,
        cancel: &CancellationToken,
    ) -> Result<(PathBuf, PathBuf), String> {
        let from = before.unwrap_or(&self.0.hooks.settings().cwd);
        let found = (self.git(
            from,
            &["rev-parse", "--show-toplevel", "--show-prefix"],
            cancel,
        ))
        .await
        .map_err(|why| {
            format!(
                "isolation: worktree needs a git repository, and {} is not in one: {why}",
                from.display()
            )
        })?;
        let (repo, prefix) = found.split_once('\n').unwrap_or((&found, ""));
        // Never one inside another: the outer one may go first.
        let repo = Path::new(repo);
        let dir = top_of(repo).map_or(repo, home_of).join(DIR);
        self.clear_up(repo, cancel).await;
        (self.private(&dir).await)
            .map_err(|e| format!("{} could not be made: {e}", dir.display()))?;
        let session = self.0.hooks.store().session_id().to_owned();
        let base = format!("{}-{name}", session.get(..8).unwrap_or(&session));
        let mut top = dir.join(&base);
        for n in 2.. {
            let taken = self.has_branch(repo, &branch_of(&top), cancel).await;
            if !taken && !self.0.workspace.fs().exists(&top).await {
                break;
            }
            top = dir.join(format!("{base}-{n}"));
        }
        if let Err(why) = self.add(repo, &top, cancel).await {
            self.discard(&top).await;
            return Err(format!("git made no worktree: {why}"));
        }
        // A join with nothing would end in a slash.
        let cwd = match prefix.trim_end_matches('/') {
            "" => top.clone(),
            prefix => top.join(prefix),
        };
        Ok((top, cwd))
    }

    /// `dir`, which git is to say nothing of.
    async fn private(&self, dir: &Path) -> std::io::Result<()> {
        let fs = self.0.workspace.fs();
        ensure_dir(&*fs, dir).await?;
        let ignore = dir.join(".gitignore");
        if !fs.exists(&ignore).await {
            fs.write(&ignore, b"*\n").await?;
        }
        Ok(())
    }

    /// The worktree `top`, there again when it was removed: an agent goes on
    /// in it.
    async fn again(&self, top: &Path, cancel: &CancellationToken) -> Result<(), String> {
        self.real()?;
        if self.0.workspace.fs().exists(&top.join(".git")).await {
            self.lock(top, cancel).await;
            return Ok(());
        }
        let home = home_of(top);
        let _ = self.git(home, &["worktree", "prune"], cancel).await;
        self.add(home, top, cancel).await.map_err(|why| {
            format!(
                "the worktree it works in, {}, is gone and could not be made again: {why}",
                top.display()
            )
        })
    }

    /// The agent's turn in its worktree is over: the worktree goes when it
    /// was the last one there and nothing is lost. Else what is to be told.
    async fn leave(&self, inside: &Inside) -> Option<Left> {
        let (top, branch) = (&inside.top, branch_of(&inside.top));
        let mut agents = self.0.agents.lock().await;
        let others = agents.get_mut(top).map_or(0, |n| {
            *n = n.saturating_sub(1);
            *n
        });
        let (why, then) = if others > 0 {
            // Its starter knows where they both work. The last one tells.
            if !inside.own {
                return None;
            }
            ("another agent still works in it".to_owned(), String::new())
        } else {
            agents.remove(top);
            if self.jobs_in(top) {
                (
                    "a background job still runs in it".to_owned(),
                    String::new(),
                )
            } else {
                let then = format!(
                    " Take what you want from there; `git worktree remove --force '{}' && git branch -D {branch}` then removes it.",
                    top.display()
                );
                (self.settle(top).await?, then)
            }
        };
        let said = format!(
            "\"{}\" worked in a git worktree, which is kept: {}, branch {branch} ({why}). None of its changes are in your own files.{then}",
            inside.name,
            top.display(),
        );
        if inside.typed {
            self.0.hooks.warn(&format!("Subagent {said}"));
        }
        Some(Left::new(inside.cwd.clone(), format!("[{said}]")))
    }

    /// Whether a background job runs in `top`.
    fn jobs_in(&self, top: &Path) -> bool {
        let jobs = self.0.jobs.as_ref().map(JobHub::running);
        jobs.is_some_and(|jobs| jobs.iter().any(|job| job.cwd.starts_with(top)))
    }

    /// Remove the worktrees a process that is gone left locked, and tell the
    /// human of each that holds work.
    async fn clear_up(&self, repo: &Path, cancel: &CancellationToken) {
        for top in self.abandoned(repo, cancel).await {
            // One of this conversation's durable jobs may outlive a process.
            if self.jobs_in(&top) {
                continue;
            }
            if let Some(why) = self.settle(&top).await {
                self.0.hooks.warn(&format!(
                    "A subagent that was cut off left work in the git worktree {}, branch {} ({why}).",
                    top.display(),
                    branch_of(&top),
                ));
            }
        }
    }
}

#[async_trait]
impl MemberRun for Inside {
    fn cwd(&self) -> Option<PathBuf> {
        Some(self.cwd.clone())
    }

    async fn closing(&self, ending: &Ending) -> Option<Left> {
        // It goes on later, in this worktree.
        if *ending == Ending::Suspended {
            return None;
        }
        self.all.leave(self).await
    }
}
