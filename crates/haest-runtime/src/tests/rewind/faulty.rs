//! A disk that refuses some writes, and lets a test slip a record in as
//! the session file is read: the faults a rewind has to tell apart. The
//! durable tests slip the human's stop in as a resumed turn's end is read.

use std::{
    io,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use async_trait::async_trait;
use haest_core::fs::{DirEntry, Fs, FsStat, MemFs};

/// What runs just before the next read, or the next append.
type OnRead = Box<dyn FnOnce() + Send>;

/// A disk over a [`MemFs`] that refuses the writes [`Faulty::refuse`]
/// names, as a full one does, and runs [`Faulty::on_next_read`] before
/// its next read.
pub(in crate::tests) struct Faulty {
    /// What landed.
    pub(in crate::tests) mem: MemFs,
    /// Writes whose bytes hold this fail; "" = every write.
    refused: Mutex<Option<&'static str>>,
    /// A refused append leaves its first half ([`Faulty::tear`]).
    tears: AtomicBool,
    on_read: Mutex<Option<OnRead>>,
    on_append: Mutex<Option<OnRead>>,
    /// The next read fails ([`Faulty::refuse_next_read`]).
    refuses_a_read: AtomicBool,
    /// Reads still forced to fail, one per read, checked before
    /// [`Faulty::on_read`] runs: an `on_next_read` hook can arm the
    /// failure for the read after its own.
    fail_reads: AtomicUsize,
}

impl Faulty {
    pub(in crate::tests) fn new() -> Arc<Self> {
        Arc::new(Self {
            mem: MemFs::new(),
            refused: Mutex::default(),
            tears: AtomicBool::new(false),
            on_read: Mutex::default(),
            on_append: Mutex::default(),
            refuses_a_read: AtomicBool::new(false),
            fail_reads: AtomicUsize::new(0),
        })
    }

    /// The next read fails, as a disk that went away does.
    #[cfg(feature = "durable")]
    pub(in crate::tests) fn refuse_next_read(&self) {
        self.refuses_a_read.store(true, Ordering::SeqCst);
    }

    /// The next `n` reads fail, as a disk that went away does.
    #[cfg(feature = "durable")]
    pub(in crate::tests) fn refuse_reads(&self, n: usize) {
        self.fail_reads.store(n, Ordering::SeqCst);
    }

    /// `then` runs once, just before the next append: what another task
    /// does while a record is written.
    #[cfg(feature = "durable")]
    pub(in crate::tests) fn on_next_append(&self, then: impl FnOnce() + Send + 'static) {
        *self.on_append.lock().unwrap() = Some(Box::new(then));
    }

    /// From now on a refused append leaves the first half of its bytes, as
    /// a full disk takes what fits: a torn line.
    pub(super) fn tear(&self) {
        self.tears.store(true, Ordering::SeqCst);
    }

    /// From now on every write whose bytes hold `holding` fails ("" = every
    /// write); None: none does.
    pub(super) fn refuse(&self, holding: Option<&'static str>) {
        *self.refused.lock().unwrap() = holding;
    }

    /// `then` runs once, just before the next read: what another task
    /// does while the reader waits.
    pub(in crate::tests) fn on_next_read(&self, then: impl FnOnce() + Send + 'static) {
        *self.on_read.lock().unwrap() = Some(Box::new(then));
    }

    fn check(&self, data: &[u8]) -> io::Result<()> {
        let refused = *self.refused.lock().unwrap();
        match refused {
            Some(holding) if String::from_utf8_lossy(data).contains(holding) => {
                Err(io::Error::other("No space left on device"))
            }
            _ => Ok(()),
        }
    }
}

/// Takes one of the `failures` left, if any are: whether this read fails.
/// One atomic step, so two reads at once cannot take the same one.
pub(in crate::tests) fn fails_one(failures: &AtomicUsize) -> bool {
    let take = |n: usize| n.checked_sub(1);
    failures
        .try_update(Ordering::SeqCst, Ordering::SeqCst, take)
        .is_ok()
}

#[async_trait]
impl Fs for Faulty {
    async fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        if fails_one(&self.fail_reads) {
            return Err(io::Error::other("Input/output error"));
        }
        let then = self.on_read.lock().unwrap().take();
        if let Some(then) = then {
            then();
        }
        if self.refuses_a_read.swap(false, Ordering::SeqCst) {
            return Err(io::Error::other("Input/output error"));
        }
        self.mem.read(path).await
    }
    async fn stat(&self, path: &Path) -> io::Result<FsStat> {
        self.mem.stat(path).await
    }
    async fn read_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>> {
        self.mem.read_dir(path).await
    }
    async fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.check(data)?;
        self.mem.write(path, data).await
    }
    async fn append(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        let then = self.on_append.lock().unwrap().take();
        if let Some(then) = then {
            then();
        }
        if let Err(full) = self.check(data) {
            if self.tears.load(Ordering::SeqCst) {
                self.mem.append(path, &data[..data.len() / 2]).await?;
            }
            return Err(full);
        }
        self.mem.append(path, data).await
    }
    async fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.mem.create_dir(path).await
    }
    async fn remove(&self, path: &Path) -> io::Result<()> {
        self.mem.remove(path).await
    }
    async fn remove_all(&self, path: &Path) -> io::Result<()> {
        self.mem.remove_all(path).await
    }
    async fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.mem.rename(from, to).await
    }
}
