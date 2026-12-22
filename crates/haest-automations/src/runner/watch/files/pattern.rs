//! Which files a rule chose.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

use globset::GlobMatcher;

use crate::{
    Files,
    rule::{at_home, glob},
};

/// Left out unless a pattern names them.
const BUILT: [&str; 3] = [".git", "node_modules", "target"];

/// The files a rule chose, by its patterns.
#[derive(Debug)]
pub(super) struct Chosen {
    files: Files,
    /// Where relative patterns start.
    base: PathBuf,
    patterns: Vec<Pattern>,
    ignore: Vec<Pattern>,
    /// The [`BUILT`] no pattern names.
    built: Vec<&'static str>,
}

/// A pattern: the directory its first wildcard is in, and the rest.
#[derive(Debug)]
struct Pattern {
    /// The directory as the rule names it, and where that leads.
    named: PathBuf,
    dir: PathBuf,
    rest: GlobMatcher,
    /// The rest goes on into directories.
    deep: bool,
}

impl Chosen {
    pub(super) fn new(files: &Files) -> io::Result<Self> {
        let base = real(&std::path::absolute(if files.dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &files.dir
        })?);
        let all = |patterns: &[String]| -> io::Result<Vec<_>> {
            patterns.iter().map(|p| Pattern::new(&base, p)).collect()
        };
        let named = |dir: &str| {
            let mut parts = files.paths.iter().flat_map(|p| Path::new(p).components());
            parts.any(|part| part.as_os_str() == dir)
        };
        for path in &files.paths {
            if base.join(at_home(Path::new(path))).is_dir() {
                let path = path.trim_end_matches('/');
                let why = format!("`{path}` is a directory: `{path}/**` is what is in it");
                return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
            }
        }
        Ok(Self {
            files: files.clone(),
            patterns: all(&files.paths)?,
            ignore: all(&files.ignore)?,
            built: BUILT.into_iter().filter(|dir| !named(dir)).collect(),
            base,
        })
    }

    /// The same files, where a directory that is a link leads elsewhere now.
    pub(super) fn moved(&self) -> io::Result<Option<Self>> {
        let mut all = self.patterns.iter().chain(&self.ignore);
        let moved = all.any(|pattern| real(&pattern.named) != pattern.dir);
        moved.then(|| Self::new(&self.files)).transpose()
    }

    /// The directories to look in, and whether in those below them too.
    pub(super) fn dirs(&self) -> impl Iterator<Item = (&Path, bool)> {
        let mut dirs = BTreeMap::new();
        for pattern in &self.patterns {
            *dirs.entry(&*pattern.dir).or_insert(false) |= pattern.deep;
        }
        dirs.into_iter()
    }

    pub(super) fn matches(&self, path: &Path) -> bool {
        self.patterns.iter().any(|pattern| pattern.matches(path))
    }

    /// Whether the directory `path` can have a chosen file in it.
    pub(super) fn enters(&self, path: &Path) -> bool {
        (self.patterns.iter())
            .any(|p| p.dir.starts_with(path) || p.deep && path.starts_with(&p.dir))
    }

    /// Whether a change at `path` can be one of a chosen file: no file that
    /// is there and was not chosen, nor anything left out.
    #[cfg(feature = "watch")]
    pub(super) fn may_hold(&self, path: &Path) -> bool {
        !self.left_out(path)
            && (self.matches(path) || !fs::symlink_metadata(path).is_ok_and(|at| at.is_file()))
    }

    /// `path` is left out, or a directory it is in.
    pub(super) fn left_out(&self, path: &Path) -> bool {
        let mut above = path.ancestors().take_while(|p| *p != self.base);
        above.any(|p| self.ignore.iter().any(|i| i.matches(p) || i.has_all_in(p)))
            || self.is_built(path)
    }

    /// It is in what every pattern that reaches it leaves out unnamed.
    fn is_built(&self, path: &Path) -> bool {
        let mut rests = (self.patterns.iter())
            .filter_map(|pattern| path.strip_prefix(&pattern.dir).ok())
            .peekable();
        let built = |part: Component<'_>| self.built.iter().any(|b| part.as_os_str() == *b);
        rests.peek().is_some() && rests.all(|rest| rest.components().any(built))
    }

    /// `path` as an event says it.
    pub(super) fn shown(&self, path: &Path) -> String {
        (path.strip_prefix(&self.base).unwrap_or(path))
            .to_string_lossy()
            .into_owned()
    }
}

impl Pattern {
    fn new(base: &Path, text: &str) -> io::Result<Self> {
        let whole = at_home(Path::new(text));
        let parts: Vec<_> = whole.components().collect();
        let wild = |part: &Component<'_>| {
            let part = part.as_os_str().to_string_lossy();
            part.contains(['*', '?', '[', '{', '\\'])
        };
        let plain = (parts.iter().position(wild)).unwrap_or(parts.len().saturating_sub(1));
        let rest: PathBuf = parts[plain..].iter().collect();
        let rest = rest.to_string_lossy();
        let wrong = |error| io::Error::new(io::ErrorKind::InvalidInput, error);
        let named = base.join(parts[..plain].iter().collect::<PathBuf>());
        Ok(Self {
            dir: real(&named),
            named,
            deep: rest.contains('/') || rest.contains("**"),
            rest: glob(&rest).map_err(wrong)?.compile_matcher(),
        })
    }

    fn matches(&self, path: &Path) -> bool {
        (path.strip_prefix(&self.dir)).is_ok_and(|rest| self.rest.is_match(rest))
    }

    /// It matches whatever is in the directory `dir`.
    fn has_all_in(&self, dir: &Path) -> bool {
        self.matches(&dir.join("x")) && self.matches(&dir.join("x/x"))
    }
}

/// `path` as the system names it, whose directories may be links: as far as
/// it is there.
fn real(path: &Path) -> PathBuf {
    for dir in path.ancestors() {
        if let Ok(real) = fs::canonicalize(dir) {
            let rest = path.strip_prefix(dir).unwrap_or(Path::new(""));
            return if rest.as_os_str().is_empty() {
                real
            } else {
                real.join(rest)
            };
        }
    }
    path.to_path_buf()
}

/// What tells a file from another at the same path: the system's number for
/// it, which Linux gives to the next one again, and when it was made.
pub(super) type Number = (u64, Option<SystemTime>);

pub(super) fn number(at: &fs::Metadata) -> Number {
    #[cfg(unix)]
    let number = std::os::unix::fs::MetadataExt::ino(at);
    #[cfg(not(unix))]
    let number = 0;
    (number, at.created().ok())
}
