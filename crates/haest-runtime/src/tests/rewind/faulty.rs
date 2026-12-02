//! A disk that refuses some writes, and lets a test slip a record in as
//! the session file is read: the faults a rewind has to tell apart.

use std::{
    io,
    path::Path,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use haest_core::fs::{DirEntry, Fs, FsStat, MemFs};

/// What runs just before the next read.
type OnRead = Box<dyn FnOnce() + Send>;

/// A disk over a [`MemFs`] that refuses the writes [`Faulty::refuse`]
/// names, as a full one does, and runs [`Faulty::on_next_read`] before
/// its next read.
pub(super) struct Faulty {
    /// What landed.
    pub(super) mem: MemFs,
    /// Writes whose bytes hold this fail; "" = every write.
    refused: Mutex<Option<&'static str>>,
    on_read: Mutex<Option<OnRead>>,
}

impl Faulty {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            mem: MemFs::new(),
            refused: Mutex::default(),
            on_read: Mutex::default(),
        })
    }

    /// From now on every write whose bytes hold `holding` fails ("" = every
    /// write); None: none does.
    pub(super) fn refuse(&self, holding: Option<&'static str>) {
        *self.refused.lock().unwrap() = holding;
    }

    /// `then` runs once, just before the next read: what another task
    /// does while the reader waits.
    pub(super) fn on_next_read(&self, then: impl FnOnce() + Send + 'static) {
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

#[async_trait]
impl Fs for Faulty {
    async fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let then = self.on_read.lock().unwrap().take();
        if let Some(then) = then {
            then();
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
        self.check(data)?;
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
