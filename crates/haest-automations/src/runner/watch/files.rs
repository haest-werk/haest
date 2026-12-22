//! Files that come, change and go. The system's word is a hint of where to
//! look: what happened is the difference to the last look, so a word lost,
//! repeated or out of order does no harm.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use globset::{GlobMatcher, GlobSet, GlobSetBuilder};
use tokio::{sync::mpsc, time::Instant};

use super::News;
use crate::{
    Change, ChangeKind, Files,
    rule::{at_home, glob},
};

/// How long nothing more must change before a burst is told, and the longest
/// that may put it off.
const QUIET: Duration = Duration::from_millis(500);
const LONGEST: Duration = Duration::from_secs(10);

/// How often to look where the system tells of no changes.
const LOOK: Duration = Duration::from_secs(5);

/// The most files one trigger watches.
const MAX_FILES: usize = 100_000;

/// More places than this to look at: look everywhere.
const MAX_HINTS: usize = 1000;

/// Left out unless a pattern names them.
const BUILT: [&str; 3] = [".git", "node_modules", "target"];

/// A place that may have changed; None: any.
type Hint = Option<PathBuf>;

/// Watch `files` until something is wrong: a directory that is gone.
pub(super) async fn watch(files: Files, news: News) -> io::Result<i32> {
    let (hint, mut hints) = mpsc::unbounded_channel();
    let every = files.every;
    let roots = roots(&files)?;
    // Before the first look, so that nothing falls between the two.
    let told = hear(&roots, hint);
    let mut every = every
        .or(told.is_none().then_some(LOOK))
        .map(|every| tokio::time::interval_at(Instant::now() + every, every));
    let mut seen = blocking(move || {
        let mut seen = Seen::new(&files, roots)?;
        seen.look(&BTreeSet::from([None]))?;
        Ok(seen)
    })
    .await?;
    loop {
        let mut places = BTreeSet::new();
        tokio::select! {
            Some(hint) = hints.recv() => {
                places.insert(hint);
                let latest = Instant::now() + LONGEST;
                let quiet = || (Instant::now() + QUIET).min(latest);
                while let Ok(Some(hint)) = tokio::time::timeout_at(quiet(), hints.recv()).await {
                    if places.len() < MAX_HINTS {
                        places.insert(hint);
                    } else {
                        places = BTreeSet::from([None]);
                    }
                    if Instant::now() >= latest {
                        break;
                    }
                }
            }
            () = next(&mut every) => {
                places.insert(None);
            }
        }
        let changes;
        (seen, changes) = blocking(move || {
            let changes = seen.look(&places)?;
            Ok((seen, changes))
        })
        .await?;
        if !changes.is_empty() {
            news.changed(changes);
        }
    }
}

impl Files {
    /// The files that match now, by path: what a watch begins with. It reads
    /// the disk, so not on an async task.
    ///
    /// # Errors
    ///
    /// As [`run_watch`](crate::run_watch).
    pub fn matching(&self) -> io::Result<Vec<String>> {
        let found = Seen::new(self, roots(self)?)?.look(&BTreeSet::from([None]))?;
        Ok(found.into_iter().map(|change| change.path).collect())
    }
}

async fn next(every: &mut Option<tokio::time::Interval>) {
    match every {
        Some(every) => {
            every.tick().await;
        }
        None => std::future::pending().await,
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    (tokio::task::spawn_blocking(work).await).unwrap_or_else(|e| Err(io::Error::other(e)))
}

/// Have the system send a hint of each change under `roots`, for as long as
/// what this returns is there. None when it cannot.
#[cfg(feature = "watch")]
fn hear(roots: &[Root], hint: mpsc::UnboundedSender<Hint>) -> Option<impl Sized + use<>> {
    use notify::{RecursiveMode, Watcher};
    let send = move |event: notify::Result<notify::Event>| match event {
        Ok(event) if !event.need_rescan() && !event.paths.is_empty() => {
            if !matches!(event.kind, notify::EventKind::Access(_)) {
                for path in event.paths {
                    let _ = hint.send(Some(path));
                }
            }
        }
        _ => {
            let _ = hint.send(None);
        }
    };
    let mut watcher = notify::recommended_watcher(send).ok()?;
    let places: BTreeMap<_, _> = (roots.iter()).fold(BTreeMap::new(), |mut places, root| {
        *places.entry(&root.dir).or_insert(false) |= root.deep;
        places
    });
    for (dir, deep) in places {
        let mode = if deep {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        watcher.watch(dir, mode).ok()?;
    }
    Some(watcher)
}

#[cfg(not(feature = "watch"))]
fn hear(_: &[Root], _: mpsc::UnboundedSender<Hint>) -> Option<()> {
    None
}

/// A pattern: the directory its first wildcard is in, and the rest.
#[derive(Debug)]
struct Root {
    dir: PathBuf,
    rest: GlobMatcher,
    /// The rest goes on into directories.
    deep: bool,
}

fn wrong(error: globset::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, error)
}

fn base(files: &Files) -> io::Result<PathBuf> {
    // The system names a file by its real path.
    fs::canonicalize(if files.dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        &files.dir
    })
}

fn roots(files: &Files) -> io::Result<Vec<Root>> {
    let base = base(files)?;
    let root = |pattern: &String| {
        let whole = at_home(Path::new(pattern));
        let parts: Vec<_> = whole.components().collect();
        let wild = |part: &std::path::Component<'_>| {
            part.as_os_str()
                .to_string_lossy()
                .contains(['*', '?', '[', '{', '\\'])
        };
        let plain = (parts.iter().position(wild)).unwrap_or(parts.len().saturating_sub(1));
        let dir = base.join(parts[..plain].iter().collect::<PathBuf>());
        let rest: PathBuf = parts[plain..].iter().collect();
        let dir = fs::canonicalize(&dir)
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", dir.display())))?;
        let rest = rest.to_string_lossy();
        Ok(Root {
            dir,
            deep: rest.contains('/') || rest.contains("**"),
            rest: glob(&rest).map_err(wrong)?.compile_matcher(),
        })
    };
    files.paths.iter().map(root).collect()
}

/// What tells two states of a file apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size: u64,
    written: Option<SystemTime>,
    /// Another one took its place, where the system numbers files.
    number: u64,
}

/// The files as they were at the last look.
#[derive(Debug)]
struct Seen {
    base: PathBuf,
    roots: Vec<Root>,
    ignore: GlobSet,
    /// The [`BUILT`] no pattern names.
    built: Vec<&'static str>,
    files: BTreeMap<PathBuf, Stamp>,
    /// When it last looked.
    at: SystemTime,
}

impl Seen {
    fn new(files: &Files, roots: Vec<Root>) -> io::Result<Self> {
        let mut ignore = GlobSetBuilder::new();
        for pattern in &files.ignore {
            ignore.add(glob(&at_home(Path::new(pattern)).to_string_lossy()).map_err(wrong)?);
        }
        let named = |dir: &str| {
            let mut patterns = files.paths.iter();
            patterns.any(|p| {
                Path::new(p)
                    .components()
                    .any(|part| part.as_os_str() == dir)
            })
        };
        Ok(Self {
            base: base(files)?,
            roots,
            ignore: ignore.build().map_err(wrong)?,
            built: BUILT.into_iter().filter(|dir| !named(dir)).collect(),
            files: BTreeMap::new(),
            at: SystemTime::now(),
        })
    }

    /// Look at `places`, and say what is different there.
    fn look(&mut self, places: &BTreeSet<Hint>) -> io::Result<Vec<Change>> {
        if let Some(gone) = self.roots.iter().find(|root| !root.dir.is_dir()) {
            let why = format!("{} is not there any more", gone.dir.display());
            return Err(io::Error::new(io::ErrorKind::NotFound, why));
        }
        let now = SystemTime::now();
        let places: BTreeSet<PathBuf> = if places.contains(&None) {
            self.roots.iter().map(|root| root.dir.clone()).collect()
        } else {
            places.iter().flatten().cloned().collect()
        };
        let mut changes = BTreeMap::new();
        for place in &places {
            let mut there = BTreeMap::new();
            self.gather(place, &mut there)?;
            let before: Vec<_> = (self.files.range(place.clone()..))
                .take_while(|(path, _)| path.starts_with(place))
                .map(|(path, stamp)| (path.clone(), *stamp))
                .collect();
            for (path, _) in before.iter().filter(|(path, _)| !there.contains_key(path)) {
                self.files.remove(path);
                changes.insert(path.clone(), ChangeKind::Deleted);
            }
            for (path, stamp) in there {
                match self.files.insert(path.clone(), stamp) {
                    None => changes.insert(path, ChangeKind::Created),
                    Some(before) if before != stamp => changes.insert(path, ChangeKind::Modified),
                    Some(_) => None,
                };
            }
        }
        if self.files.len() > MAX_FILES {
            return Err(io::Error::other(format!(
                "more than {MAX_FILES} files match: name fewer"
            )));
        }
        let before = std::mem::replace(&mut self.at, now);
        Ok((changes.into_iter())
            .map(|(path, kind)| {
                let at = changed_at(&path).filter(|at| (before..now).contains(at));
                let at = at.unwrap_or(now).duration_since(UNIX_EPOCH);
                let at = at.map_or(0, |at| u64::try_from(at.as_millis()).unwrap_or(u64::MAX));
                Change::new(self.shown(&path), kind, at)
            })
            .collect())
    }

    fn shown(&self, path: &Path) -> String {
        (path.strip_prefix(&self.base).unwrap_or(path))
            .to_string_lossy()
            .into_owned()
    }

    /// The files at and under `place` that are watched.
    fn gather(&self, place: &Path, found: &mut BTreeMap<PathBuf, Stamp>) -> io::Result<()> {
        let under = |root: &&Root| place.starts_with(&root.dir) || root.dir.starts_with(place);
        let mut roots = self.roots.iter().filter(under).peekable();
        if roots.peek().is_none() || self.left_out(place) {
            return Ok(());
        }
        let Ok(at) = fs::symlink_metadata(place) else {
            return Ok(());
        };
        if !at.is_dir() {
            if roots.any(|root| root.matches(place)) {
                found.insert(place.to_path_buf(), Stamp::of(&at));
            }
            return Ok(());
        }
        let enter = roots.any(|root| root.deep || root.dir.starts_with(place));
        // A directory that goes while it is read has nothing in it.
        let Some(entries) = fs::read_dir(place).ok().filter(|_| enter) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            self.gather(&entry.path(), found)?;
            if found.len() > MAX_FILES {
                break;
            }
        }
        Ok(())
    }

    /// `path` is ignored, with all that is in it when it is a directory.
    fn left_out(&self, path: &Path) -> bool {
        let shown = path.strip_prefix(&self.base).unwrap_or(path);
        let all_in = |dir: &Path| {
            self.ignore.is_match(dir.join("x")) && self.ignore.is_match(dir.join("x/x"))
        };
        let built = |root: &Root| {
            let parts = path.strip_prefix(&root.dir).ok();
            parts.is_some_and(|parts| {
                (parts.components()).any(|part| self.built.iter().any(|b| part.as_os_str() == *b))
            })
        };
        self.ignore.is_match(shown)
            || all_in(shown)
            || self
                .roots
                .iter()
                .filter(|root| path.starts_with(&root.dir))
                .all(built)
                && self.roots.iter().any(|root| path.starts_with(&root.dir))
    }
}

impl Root {
    fn matches(&self, path: &Path) -> bool {
        (path.strip_prefix(&self.dir)).is_ok_and(|rest| self.rest.is_match(rest))
    }
}

impl Stamp {
    fn of(at: &fs::Metadata) -> Self {
        Self {
            size: at.len(),
            written: at.modified().ok(),
            #[cfg(unix)]
            number: std::os::unix::fs::MetadataExt::ino(at),
            #[cfg(not(unix))]
            number: 0,
        }
    }
}

/// When `path` came, changed or went: the time of the directory it is not in
/// any more. A tool may give a file an old time (`cp -p`), so on unix it is
/// that of the last change of any kind, which none can.
fn changed_at(path: &Path) -> Option<SystemTime> {
    let at = |path| fs::symlink_metadata(path).ok();
    let at = at(path).or_else(|| at(path.parent()?))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let seconds = Duration::from_secs(u64::try_from(at.ctime()).ok()?);
        let rest = Duration::from_nanos(u64::try_from(at.ctime_nsec()).ok()?);
        UNIX_EPOCH.checked_add(seconds + rest)
    }
    #[cfg(not(unix))]
    at.modified().ok()
}
