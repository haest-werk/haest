//! Files that come, change and go. The system's word is a hint of where to
//! look: what happened is the difference to the last look (seen.rs), so a
//! word lost, repeated or out of order does no harm.

mod pattern;
mod seen;

use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use pattern::{Chosen, Number};
use seen::Seen;
use tokio::{sync::Notify, time::Instant};

use super::{LOOK, News};
use crate::Files;

/// How long nothing more must change before a burst is told, and the longest
/// that may put it off.
const QUIET: Duration = Duration::from_millis(500);
const LONGEST: Duration = Duration::from_secs(10);

/// More places than this to look at: look everywhere.
#[cfg(feature = "watch")]
const MAX_HINTS: usize = 1000;

/// Watch `files` until something is wrong.
pub(super) async fn watch(files: Files, news: News) -> io::Result<()> {
    let hints = Hints::default();
    let every = files.every;
    let to = hints.clone();
    let (mut ears, mut seen) = blocking(move || {
        let chosen = Arc::new(Chosen::new(&files)?);
        // Before the first look, so that nothing falls between the two.
        let ears = Ears::new(chosen.clone(), to);
        Ok((ears, Seen::first(&chosen)?))
    })
    .await?;
    // Nothing in a `Files` a program made says that it is more than 0.
    let look = every.unwrap_or(LOOK).max(Duration::from_millis(1));
    let mut looks = tokio::time::interval_at(Instant::now() + look, look);
    looks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let hinted = tokio::select! {
            () = hints.come() => true,
            _ = looks.tick() => false,
        };
        if hinted {
            let latest = Instant::now() + LONGEST;
            let quiet = || (Instant::now() + QUIET).min(latest);
            while tokio::time::timeout_at(quiet(), hints.come()).await.is_ok()
                && Instant::now() < latest
            {}
        }
        let to = hints.clone();
        let changes;
        (ears, seen, changes) = blocking(move || {
            let mut places = to.take();
            if !hinted && (ears.moved()? || ears.deaf() || every.is_some()) {
                places = Places::Any;
            }
            let changes = seen.look(&ears.chosen, &places)?;
            Ok((ears, seen, changes))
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
        let chosen = Chosen::new(self)?;
        Ok(Seen::first(&chosen)?.shown(&chosen))
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    (tokio::task::spawn_blocking(work).await).unwrap_or_else(|e| Err(io::Error::other(e)))
}

/// Where something may have changed.
#[derive(Debug)]
enum Places {
    Any,
    These(BTreeSet<PathBuf>),
}

impl Default for Places {
    fn default() -> Self {
        Self::These(BTreeSet::new())
    }
}

/// The places the system named since the last look.
#[derive(Debug, Clone, Default)]
struct Hints(Arc<(Mutex<Places>, Notify)>);

impl Hints {
    fn come(&self) -> impl Future<Output = ()> {
        self.0.1.notified()
    }

    fn take(&self) -> Places {
        let mut places = (self.0.0.lock()).unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *places)
    }

    /// `path` may have changed; None: any.
    #[cfg(feature = "watch")]
    fn add(&self, path: Option<PathBuf>) {
        let mut places = (self.0.0.lock()).unwrap_or_else(PoisonError::into_inner);
        match (&mut *places, path) {
            (Places::These(these), Some(path)) if these.len() < MAX_HINTS => {
                these.insert(path);
            }
            _ => *places = Places::Any,
        }
        drop(places);
        self.0.1.notify_one();
    }
}

/// What has the system send hints, and the directories it is about.
struct Ears {
    chosen: Arc<Chosen>,
    hints: Hints,
    /// The number of each: a directory that was made anew is another one,
    /// of which the system may say nothing.
    numbers: Vec<Option<Number>>,
    system: Option<System>,
}

impl Ears {
    fn new(chosen: Arc<Chosen>, hints: Hints) -> Self {
        let numbers = numbers(&chosen);
        let system = System::hear(&chosen, &hints);
        Self {
            chosen,
            hints,
            numbers,
            system,
        }
    }

    /// Whether a directory came, went, was made anew or leads elsewhere
    /// since the last time: then it listens to those that are there now.
    fn moved(&mut self) -> io::Result<bool> {
        let chosen = self.chosen.moved()?.map(Arc::new);
        let moved = chosen.is_some() || numbers(&self.chosen) != self.numbers;
        if moved {
            let chosen = chosen.unwrap_or_else(|| self.chosen.clone());
            *self = Self::new(chosen, self.hints.clone());
        }
        Ok(moved)
    }

    /// The system does not say what changes.
    fn deaf(&self) -> bool {
        self.system.is_none()
    }
}

fn numbers(chosen: &Chosen) -> Vec<Option<Number>> {
    let number = |dir: &Path| std::fs::metadata(dir).ok().map(|at| pattern::number(&at));
    chosen.dirs().map(|(dir, _)| number(dir)).collect()
}

#[cfg(feature = "watch")]
struct System {
    _watcher: notify::RecommendedWatcher,
}

#[cfg(feature = "watch")]
impl System {
    /// None when the system cannot.
    fn hear(chosen: &Arc<Chosen>, hints: &Hints) -> Option<Self> {
        use notify::{RecursiveMode, Watcher};
        let (which, hints) = (chosen.clone(), hints.clone());
        let send = move |event: notify::Result<notify::Event>| match event {
            Ok(event) if !event.need_rescan() && !event.paths.is_empty() => {
                let read = matches!(event.kind, notify::EventKind::Access(_));
                let paths = event.paths.into_iter();
                (paths.filter(|path| !read && which.may_hold(path)))
                    .for_each(|path| hints.add(Some(path)));
            }
            _ => hints.add(None),
        };
        let mut watcher = notify::recommended_watcher(send).ok()?;
        for (dir, deep) in chosen.dirs().filter(|(dir, _)| dir.is_dir()) {
            let mode = if deep {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            watcher.watch(dir, mode).ok()?;
        }
        Some(Self { _watcher: watcher })
    }
}

#[cfg(not(feature = "watch"))]
struct System;

#[cfg(not(feature = "watch"))]
impl System {
    fn hear(_: &Arc<Chosen>, _: &Hints) -> Option<Self> {
        None
    }
}
