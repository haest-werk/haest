//! The files as they were at the last look, and what is different now.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use super::{
    Places,
    pattern::{Chosen, number},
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
    number: u64,
}

#[derive(Debug)]
pub(super) struct Seen {
    chosen: Arc<Chosen>,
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
    pub(super) fn new(chosen: Arc<Chosen>) -> Self {
        Self {
            chosen,
            files: BTreeMap::new(),
            at: SystemTime::now(),
        }
    }

    /// Look at `places`, and say what is different there.
    pub(super) fn look(&mut self, places: &Places) -> io::Result<Vec<Change>> {
        let from = SystemTime::now();
        let mut changes = BTreeMap::new();
        let places: Vec<&Path> = match places {
            Places::Any => self.chosen.dirs().map(|(dir, _)| dir).collect(),
            Places::These(these) => these.iter().map(PathBuf::as_path).collect(),
        };
        for place in places {
            let mut found = Found::default();
            if !self.chosen.left_out(place) {
                found.gather(&self.chosen, place)?;
            }
            let gone: Vec<_> = (self.files.range(place.to_path_buf()..))
                .map(|(path, _)| path)
                .take_while(|path| path.starts_with(place))
                .filter(|path| !found.files.contains_key(*path))
                .filter(|path| !found.dark.iter().any(|dark| path.starts_with(dark)))
                .cloned()
                .collect();
            for path in gone {
                self.files.remove(&path);
                changes.insert(path, ChangeKind::Deleted);
            }
            for (path, stamp) in found.files {
                match self.files.insert(path.clone(), stamp) {
                    None => changes.insert(path, ChangeKind::Created),
                    Some(before) if before != stamp => changes.insert(path, ChangeKind::Modified),
                    Some(_) => None,
                };
            }
        }
        if self.files.len() > MAX_FILES {
            return Err(too_many(MAX_FILES, "files match"));
        }
        let (before, now) = (std::mem::replace(&mut self.at, from), SystemTime::now());
        Ok((changes.into_iter())
            .map(|(path, kind)| {
                let at = changed_at(&path, before, now).duration_since(UNIX_EPOCH);
                let at = at.map_or(0, |at| u64::try_from(at.as_millis()).unwrap_or(u64::MAX));
                Change::new(self.chosen.shown(&path), kind, at)
            })
            .collect())
    }
}

impl Found {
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
