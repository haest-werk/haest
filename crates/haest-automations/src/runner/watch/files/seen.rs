//! The files as they were at the last look, and what is different now.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use super::{
    Places,
    pattern::{Chosen, Number, number},
};
use crate::{Change, ChangeKind};

/// The most files one trigger watches, and the most it looks at to find them.
const MAX_FILES: usize = 100_000;
const MAX_LOOKED_AT: usize = 1_000_000;

/// What tells two states of a file apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size: u64,
    written: Option<SystemTime>,
    /// Another one took its place.
    number: Number,
}

#[derive(Debug)]
pub(super) struct Seen {
    files: BTreeMap<PathBuf, Stamp>,
    /// When the last look began.
    at: SystemTime,
}

/// What one look found.
#[derive(Debug, Default)]
struct Found {
    files: BTreeMap<PathBuf, Stamp>,
    /// Where it could not look: nothing is known of what is there.
    dark: Vec<PathBuf>,
    looked_at: usize,
}

impl Seen {
    /// The first look: everything `chosen` that is there now.
    pub(super) fn first(chosen: &Chosen) -> io::Result<Self> {
        let at = SystemTime::now();
        let files = Found::at(chosen, chosen.dirs().map(|(dir, _)| dir))?.files;
        enough(&files)?;
        Ok(Self { files, at })
    }

    /// The files, as an event says them.
    pub(super) fn shown(&self, chosen: &Chosen) -> Vec<String> {
        self.files.keys().map(|path| chosen.shown(path)).collect()
    }

    /// Look at `places`, and say what is different there.
    pub(super) fn look(&mut self, chosen: &Chosen, places: &Places) -> io::Result<Vec<Change>> {
        let from = SystemTime::now();
        let (found, before): (_, Vec<_>) = match places {
            Places::Any => (
                Found::at(chosen, chosen.dirs().map(|(dir, _)| dir))?,
                self.files.keys().collect(),
            ),
            Places::These(these) => (
                Found::at(chosen, these.iter().map(PathBuf::as_path))?,
                these.iter().flat_map(|place| self.under(place)).collect(),
            ),
        };
        let gone = (before.into_iter())
            .filter(|path| !found.files.contains_key(*path))
            .filter(|path| !found.dark.iter().any(|dark| path.starts_with(dark)));
        let mut changes: BTreeMap<_, _> = gone
            .map(|path| (path.clone(), ChangeKind::Deleted))
            .collect();
        for path in changes.keys() {
            self.files.remove(path);
        }
        for (path, stamp) in found.files {
            match self.files.insert(path.clone(), stamp) {
                None => changes.insert(path, ChangeKind::Created),
                Some(before) if before != stamp => changes.insert(path, ChangeKind::Modified),
                Some(_) => None,
            };
        }
        enough(&self.files)?;
        let (before, now) = (std::mem::replace(&mut self.at, from), SystemTime::now());
        Ok((changes.into_iter())
            .map(|(path, kind)| {
                let at = changed_at(&path, before, now).duration_since(UNIX_EPOCH);
                let at = at.map_or(0, |at| u64::try_from(at.as_millis()).unwrap_or(u64::MAX));
                Change::new(chosen.shown(&path), kind, at)
            })
            .collect())
    }

    /// The files at and under `place`.
    fn under<'a>(&'a self, place: &'a Path) -> impl Iterator<Item = &'a PathBuf> {
        (self.files.range(place.to_path_buf()..))
            .map(|(path, _)| path)
            .take_while(move |path| path.starts_with(place))
    }
}

fn enough(files: &BTreeMap<PathBuf, Stamp>) -> io::Result<()> {
    if files.len() > MAX_FILES {
        return Err(too_many(MAX_FILES, "files match"));
    }
    Ok(())
}

impl Found {
    fn at<'a>(chosen: &Chosen, places: impl Iterator<Item = &'a Path>) -> io::Result<Self> {
        let mut found = Self::default();
        for place in places.filter(|place| !chosen.left_out(place)) {
            found.gather(chosen, place)?;
        }
        Ok(found)
    }

    /// The chosen files at and under `place`. No link is followed.
    fn gather(&mut self, chosen: &Chosen, place: &Path) -> io::Result<()> {
        self.looked_at += 1;
        if self.looked_at > MAX_LOOKED_AT {
            return Err(too_many(MAX_LOOKED_AT, "files are where it looks"));
        }
        let at = match fs::symlink_metadata(place) {
            Ok(at) => at,
            Err(error) => {
                self.not_seen(place, &error);
                return Ok(());
            }
        };
        if !at.is_dir() {
            if chosen.matches(place) {
                self.files.insert(place.to_path_buf(), Stamp::of(&at));
            }
            return Ok(());
        }
        if !chosen.enters(place) {
            return Ok(());
        }
        let entries = match fs::read_dir(place) {
            Ok(entries) => entries,
            Err(error) => {
                self.not_seen(place, &error);
                return Ok(());
            }
        };
        for entry in entries {
            match entry.map(|entry| entry.path()) {
                Ok(path) if chosen.left_out(&path) => {}
                Ok(path) => self.gather(chosen, &path)?,
                Err(error) => self.not_seen(place, &error),
            }
        }
        Ok(())
    }

    /// What is not there is gone; of what cannot be read nothing is known.
    fn not_seen(&mut self, place: &Path, error: &io::Error) {
        use io::ErrorKind::{NotADirectory, NotFound};
        if !matches!(error.kind(), NotFound | NotADirectory) {
            self.dark.push(place.to_path_buf());
        }
    }
}

fn too_many(most: usize, what: &str) -> io::Error {
    io::Error::other(format!("more than {most} {what}: name fewer"))
}

impl Stamp {
    fn of(at: &fs::Metadata) -> Self {
        Self {
            size: at.len(),
            written: at.modified().ok(),
            number: number(at),
        }
    }
}

/// When `path` came, changed or went, between two looks: its own time, or,
/// when it is gone or was moved here with its directory, that of the nearest
/// directory above that changed since. A tool may give a file an old time
/// (`cp -p`), so on unix it is that of the last change of any kind, which
/// none can.
fn changed_at(path: &Path, before: SystemTime, now: SystemTime) -> SystemTime {
    (path.ancestors())
        .filter_map(|path| touched(&fs::symlink_metadata(path).ok()?))
        .find(|at| (before..=now).contains(at))
        .unwrap_or(now)
}

#[cfg(unix)]
fn touched(at: &fs::Metadata) -> Option<SystemTime> {
    use std::{os::unix::fs::MetadataExt, time::Duration};
    let seconds = Duration::from_secs(u64::try_from(at.ctime()).ok()?);
    let rest = Duration::from_nanos(u64::try_from(at.ctime_nsec()).ok()?);
    UNIX_EPOCH.checked_add(seconds + rest)
}

#[cfg(not(unix))]
fn touched(at: &fs::Metadata) -> Option<SystemTime> {
    at.modified().ok()
}
