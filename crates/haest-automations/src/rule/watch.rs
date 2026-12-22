//! What a rule listens to on the machine itself: `file`, `process` and
//! `socket`.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use super::{
    reader::{At, Reader},
    trigger::Trigger,
};

/// The most files' names an event has.
pub(crate) const MAX_PATHS: usize = 20;

/// Something of this machine to listen to.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Watch {
    /// Files that come, change or go.
    Files(Files),
    /// A process, for its end.
    #[non_exhaustive]
    Process {
        /// Its number.
        pid: u32,
    },
    /// A Unix socket to make, for each line written to it.
    #[non_exhaustive]
    Socket {
        /// Where.
        path: PathBuf,
    },
}

/// Which files to watch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Files {
    /// Where a relative pattern starts; empty: the current directory.
    pub dir: PathBuf,
    /// Patterns: `*` and `?` stay in one directory, `**` is any number.
    pub paths: Vec<String>,
    /// Patterns of what is left out of those.
    pub ignore: Vec<String>,
    /// How often to look without being told of a change, for a disk that
    /// tells of none (one on the network).
    pub every: Option<Duration>,
}

/// What of files is an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileTrigger {
    pub(crate) files: Files,
    /// None: every kind.
    pub(crate) types: Vec<ChangeKind>,
    /// What the rule's own runs changed is an event too.
    pub(crate) own: bool,
}

/// A file that is another than it was.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Change {
    /// Its path, from [`Files::dir`] when it is in there.
    pub path: String,
    /// What happened to it.
    pub kind: ChangeKind,
    /// When, in ms since the epoch: a rule does not hear what its own run
    /// changed.
    pub at: u64,
}

impl Change {
    /// A change.
    pub fn new(path: impl Into<String>, kind: ChangeKind, at: u64) -> Self {
        Self {
            path: path.into(),
            kind,
            at,
        }
    }
}

/// What happened to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChangeKind {
    /// It is new.
    Created,
    /// It was written.
    Modified,
    /// It is gone.
    Deleted,
}

impl ChangeKind {
    const ALL: [(&'static str, Self); 3] = [
        ("created", Self::Created),
        ("modified", Self::Modified),
        ("deleted", Self::Deleted),
    ];

    /// Its word in a rule.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
        }
    }
}

impl Watch {
    /// The same with every relative path taken from `dir`.
    #[must_use]
    pub fn within(self, dir: &Path) -> Self {
        match self {
            Self::Files(files) => Self::Files(Files {
                dir: dir.join(&files.dir),
                ..files
            }),
            Self::Socket { path } => Self::Socket {
                path: dir.join(at_home(&path)),
            },
            other => other,
        }
    }
}

/// `path` with the user's own directory for a `~` it starts with.
pub(crate) fn at_home(path: &Path) -> PathBuf {
    match (path.strip_prefix("~"), std::env::home_dir()) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => path.to_path_buf(),
    }
}

/// `pattern` as `paths` and `paths-ignore` read it.
pub(crate) fn glob(pattern: &str) -> Result<globset::Glob, globset::Error> {
    globset::GlobBuilder::new(pattern)
        .literal_separator(true)
        .build()
}

impl Reader<'_> {
    pub(super) fn files(&mut self, at: &At<'_>) -> Option<Trigger> {
        let keys = ["paths", "paths-ignore", "types", "every", "self-events"];
        let fields = self.map(at, &keys)?;
        let paths = (self.needed(&fields, "paths")).and_then(|at| self.patterns(&at));
        let ignore = match fields.get("paths-ignore") {
            Some(at) => self.patterns(&at),
            None => Some(Vec::new()),
        };
        let types = match fields.get("types") {
            Some(at) => (at.items().iter())
                .map(|item| self.one_of(item, &ChangeKind::ALL))
                .collect(),
            None => Some(Vec::new()),
        };
        let every = match fields.get("every") {
            Some(at) => self.at_least_a_second(&at).map(Some),
            None => Some(None),
        };
        let own = fields.get("self-events").map(|at| self.yes(&at));
        Some(Trigger::File(Box::new(FileTrigger {
            files: Files {
                dir: PathBuf::new(),
                paths: paths?,
                ignore: ignore?,
                every: every?,
            },
            types: types?,
            own: own.unwrap_or(Some(false))?,
        })))
    }

    fn patterns(&mut self, at: &At<'_>) -> Option<Vec<String>> {
        let items = at.items();
        if items.is_empty() {
            return self.expected(at, "at least one pattern, as `src/**/*.rs`");
        }
        let read = |reader: &mut Self, item: &At<'_>| {
            let pattern = reader.text(item)?;
            if pattern.starts_with('!') {
                return reader.expected(item, "a pattern without `!`: `paths-ignore` leaves out");
            }
            if Path::new(pattern)
                .components()
                .any(|c| c.as_os_str() == "..")
            {
                return reader.expected(item, "a pattern without `..`");
            }
            match glob(pattern) {
                Ok(_) => Some(pattern.to_string()),
                Err(e) => reader.expected(item, &format!("a pattern: {}", e.kind())),
            }
        };
        let found: Vec<_> = items.iter().map(|item| read(self, item)).collect();
        found.into_iter().collect()
    }

    pub(super) fn process(&mut self, at: &At<'_>) -> Option<Trigger> {
        let fields = self.map(at, &["pid"])?;
        let at = self.needed(&fields, "pid")?;
        let pid = (self.text(&at)?.parse().ok()).filter(|pid| (1..=i32::MAX as u32).contains(pid));
        match pid {
            Some(pid) => Some(Trigger::Process { pid }),
            None => self.expected(&at, "the number of a process"),
        }
    }

    pub(super) fn socket(&mut self, at: &At<'_>) -> Option<Trigger> {
        let fields = self.map(at, &["path"])?;
        let at = self.needed(&fields, "path")?;
        let path = self.text(&at)?.into();
        Some(Trigger::Socket { path })
    }
}
