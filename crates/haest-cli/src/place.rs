//! Where haest works, as the terminal names it: the working directory with
//! the home directory as `~`, and the git branch checked out there. The
//! banner and the TUI's status rows say it, and a tool call's header names
//! its path from it (PLAN D85).

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use crate::{markdown::tabs, render::inert};

/// The working directory, and how it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    cwd: PathBuf,
    home: PathBuf,
    /// `cwd` with the home directory as `~`.
    shown: String,
    /// The branch checked out, as of the last look.
    branch: Option<String>,
}

impl Place {
    /// `cwd`, `home` the home directory; its branch read now.
    pub(crate) fn of(cwd: PathBuf, home: &Path) -> Self {
        let shown = shown(&cwd, home);
        let branch = branch(&cwd);
        let home = home.to_owned();
        Self {
            cwd,
            home,
            shown,
            branch,
        }
    }

    /// `path` as the terminal names it from here: inside the working
    /// directory relative to it (`.` for itself), elsewhere under home after
    /// `~`, anywhere else as it is; a relative one as it is too.
    pub(crate) fn name<'a>(&self, path: &'a str) -> Cow<'a, str> {
        let at = Path::new(path);
        if let Ok(inside) = at.strip_prefix(&self.cwd) {
            return match inside.to_str() {
                Some("") => Cow::Borrowed("."),
                Some(rel) => Cow::Borrowed(rel),
                None => Cow::Borrowed(path),
            };
        }
        under_home(at, &self.home).map_or(Cow::Borrowed(path), Cow::Owned)
    }

    /// The branch, read again (a turn may have switched it).
    pub(crate) fn look_again(&mut self) {
        self.branch = branch(&self.cwd);
    }

    /// `~/projects/haest (main)`: the directory, and the branch when it is
    /// in a git checkout.
    pub(crate) fn line(&self) -> String {
        match &self.branch {
            Some(branch) => format!("{} ({branch})", self.shown),
            None => self.shown.clone(),
        }
    }
}

/// A git checkout made for a test at `rel` under the home `home`, on
/// `branch`.
#[cfg(test)]
pub(crate) fn checkout(home: &Path, rel: &str, branch: &str) -> PathBuf {
    let dir = home.join(rel);
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join(".git/HEAD"), format!("ref: refs/heads/{branch}\n")).unwrap();
    dir
}

/// `path` as the terminal shows it: under `home` after `~`, anywhere else
/// as it is; [`on_one_row`].
pub(crate) fn shown(path: &Path, home: &Path) -> String {
    let shown = under_home(path, home).unwrap_or_else(|| path.display().to_string());
    on_one_row(&shown)
}

/// A name from the file system (a directory's, a branch's) as one row of
/// the screen shows it: [`inert`], a tab as spaces and a line break as
/// `\n`, so neither moves the cursor off the row.
fn on_one_row(name: &str) -> String {
    tabs(&inert(name).replace('\n', "\\n"), 0)
}

/// `path` with `home` as `~`, when it is under it (a home of `/`, which
/// is no one's, is not shortened).
fn under_home(path: &Path, home: &Path) -> Option<String> {
    if home == Path::new("/") {
        return None;
    }
    let rest = path.strip_prefix(home).ok()?;
    Some(if rest.as_os_str().is_empty() {
        "~".to_owned()
    } else {
        format!("~/{}", rest.display())
    })
}

/// The branch checked out in the git checkout `dir` is in: its name, the
/// first 7 of its commit when none is (a detached head); None outside one
/// or when git's files do not say. A worktree's `.git` file names where its
/// own `HEAD` is.
fn branch(dir: &Path) -> Option<String> {
    let dot_git = dir
        .ancestors()
        .map(|d| d.join(".git"))
        .find(|g| g.exists())?;
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        let file = std::fs::read_to_string(&dot_git).ok()?;
        let to = file.strip_prefix("gitdir:")?.trim();
        dot_git.parent()?.join(to)
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    let name = match head.strip_prefix("ref:") {
        Some(reference) => {
            let reference = reference.trim();
            reference.strip_prefix("refs/heads/").unwrap_or(reference)
        }
        None => head.get(..7)?,
    };
    (!name.is_empty()).then(|| on_one_row(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_in_home_is_shown_under_a_tilde() {
        let home = Path::new("/Users/j");
        let shown = |dir: &str, home: &Path| Place::of(dir.into(), home).line();
        assert_eq!(shown("/Users/j/p/haest", home), "~/p/haest");
        assert_eq!(shown("/Users/j", home), "~");
        assert_eq!(shown("/Users/jo/p", home), "/Users/jo/p");
        assert_eq!(shown("/p", Path::new("/")), "/p");
    }

    /// A path is named from where haest works: relative inside it, after
    /// `~` elsewhere under home, else as it is.
    #[test]
    fn a_path_is_named_from_where_haest_works() {
        let place = Place::of("/Users/j/work".into(), Path::new("/Users/j"));
        assert_eq!(place.name("/Users/j/work/src/a.rs"), "src/a.rs");
        assert_eq!(place.name("/Users/j/work"), ".");
        assert_eq!(place.name("/Users/j/workshop/a.rs"), "~/workshop/a.rs");
        assert_eq!(place.name("/Users/jo/a.rs"), "/Users/jo/a.rs");
        assert_eq!(place.name("src/a.rs"), "src/a.rs");
        let rootless = Place::of("/w".into(), Path::new("/"));
        assert_eq!(rootless.name("/etc/hosts"), "/etc/hosts");
    }

    /// The branch is read from git's own files: a checkout's, from any
    /// directory under it; a worktree's, through its `.git` file; a
    /// detached head as its commit's first 7.
    #[test]
    fn the_branch_is_the_one_git_says_is_checked_out() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src/deep")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/feat/x\n").unwrap();
        assert_eq!(branch(&repo).as_deref(), Some("feat/x"));
        assert_eq!(branch(&repo.join("src/deep")).as_deref(), Some("feat/x"));

        let work = tmp.path().join("work");
        let own = repo.join(".git/worktrees/work");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(own.join("HEAD"), "0123456789abcdef0123\n").unwrap();
        std::fs::write(work.join(".git"), "gitdir: ../repo/.git/worktrees/work\n").unwrap();
        assert_eq!(branch(&work).as_deref(), Some("0123456"));

        let mut place = Place::of(repo.clone(), tmp.path());
        assert_eq!(place.line(), "~/repo (feat/x)");
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        place.look_again();
        assert_eq!(place.line(), "~/repo (main)");
    }

    /// A tab or a line break in the directory's name or the branch's is
    /// shown on the one row, never acted on: a tab would jump to the
    /// terminal's next tab stop past the row's width, a line break start a
    /// row at the left edge.
    #[test]
    fn a_tab_or_a_line_break_in_the_place_stays_on_its_row() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = checkout(tmp.path(), "a\tb\nc", "fix\tit\nnow");
        let line = Place::of(dir, tmp.path()).line();
        assert!(!line.contains(['\t', '\n']), "{line:?}");
        for part in ["a", "b", "c", "fix", "it", "now"] {
            assert!(line.contains(part), "{line:?}");
        }
    }

    #[test]
    fn outside_a_checkout_there_is_no_branch() {
        let tmp = tempfile::tempdir().unwrap();
        // The temp dir's parents hold no checkout on any machine that runs
        // the tests (`/tmp`, `/var/folders`).
        assert_eq!(branch(tmp.path()), None);
        assert_eq!(
            Place::of(tmp.path().into(), Path::new("/")).line(),
            tmp.path().display().to_string()
        );
    }
}
