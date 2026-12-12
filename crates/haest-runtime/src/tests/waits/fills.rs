//! [`Fills`]: a disk that fills up, loses a record, or fails reads on
//! cue, for the wait tests that need the session file to misbehave
//! (full_disk.rs, read_back.rs).

use std::{
    io,
    path::Path,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use async_trait::async_trait;
use haest_core::fs::{DirEntry, Fs, FsStat};

use super::*;

/// A disk that fills up: while `full`, nothing more is written.
pub(super) struct Fills {
    pub(super) fs: Arc<MemFs>,
    full: Arc<AtomicBool>,
    /// It fills once a record holding all of these was appended (each on
    /// its own: a record's keys come in either order).
    pub(super) fills_after: &'static [&'static str],
    /// A record holding this is lost, though its append says it was
    /// written.
    pub(super) loses: Option<&'static str>,
    /// Reads still forced to fail, one per read (T91): armed by a
    /// test after its turn waits, so only the reads that follow pay.
    pub(super) fail_reads: Arc<AtomicUsize>,
    /// The next append lands whole but reports failure (its newline
    /// stripped): the record is in the file anyway (T91, reverse).
    pub(super) misfires: Arc<AtomicBool>,
    /// After an append holding this marker lands, this many reads
    /// fail (T91): stages "sync passed, read-back fails" and "the
    /// arming read after a waiting turn fails".
    pub(super) fail_reads_after: Option<(&'static str, usize)>,
}

impl Fills {
    pub(super) fn new(full: &Arc<AtomicBool>) -> Self {
        Self {
            fs: Arc::new(MemFs::new()),
            full: full.clone(),
            fills_after: &[],
            loses: None,
            fail_reads: Arc::new(AtomicUsize::new(0)),
            misfires: Arc::new(AtomicBool::new(false)),
            fail_reads_after: None,
        }
    }

    fn check(&self) -> io::Result<()> {
        if self.full.load(Ordering::SeqCst) {
            return Err(io::Error::other("No space left on device"));
        }
        Ok(())
    }
}

#[async_trait]
impl Fs for Fills {
    async fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        if self.fail_reads.load(Ordering::SeqCst) > 0 {
            self.fail_reads.fetch_sub(1, Ordering::SeqCst);
            return Err(io::Error::other("read failed (injected)"));
        }
        self.fs.read(path).await
    }
    async fn stat(&self, path: &Path) -> io::Result<FsStat> {
        self.fs.stat(path).await
    }
    async fn read_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>> {
        self.fs.read_dir(path).await
    }
    async fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.check()?;
        self.fs.write(path, data).await
    }
    async fn append(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.check()?;
        let record = String::from_utf8_lossy(data);
        if let Some((marker, reads)) = self.fail_reads_after
            && record.contains(marker)
        {
            self.fail_reads.store(reads, Ordering::SeqCst);
        }
        if self.loses.is_some_and(|text| record.contains(text)) {
            return Ok(());
        }
        if self.misfires.swap(false, Ordering::SeqCst) {
            let landed = data.strip_suffix(b"\n").unwrap_or(data);
            self.fs.append(path, landed).await?;
            return Err(io::Error::other("append failed after landing (injected)"));
        }
        self.fs.append(path, data).await?;
        let fills = &self.fills_after;
        if !fills.is_empty() && fills.iter().all(|text| record.contains(text)) {
            self.full.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
    async fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.fs.create_dir(path).await
    }
    async fn remove(&self, path: &Path) -> io::Result<()> {
        self.fs.remove(path).await
    }
    async fn remove_all(&self, path: &Path) -> io::Result<()> {
        self.fs.remove_all(path).await
    }
    async fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.fs.rename(from, to).await
    }
}

/// A durable conversation over `fs` whose model answers from `model`.
pub(super) async fn over(fs: Fills, model: &ScriptedProvider) -> Runtime<Recorded> {
    let inputs = RuntimeInputs::new(durable(), World::files(fs))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap()
}
