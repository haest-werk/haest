//! The reading side of a detached job's files: what it printed, how much
//! of it, how many cuts its watchdog made, and an ended job's output cut
//! down to its end.

use std::io::{self, SeekFrom};

#[cfg(doc)]
use haest_core::workspace::Detach;
use haest_core::workspace::{Cuts, JobFiles};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use super::{cut_count, ended};

/// [`Detach::read`]: up to `max` bytes of the output from `from`; none
/// when the file is gone.
pub(super) async fn read(files: &JobFiles, from: u64, max: usize) -> io::Result<Vec<u8>> {
    let mut file = match tokio::fs::File::open(files.output()).await {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    file.seek(SeekFrom::Start(from)).await?;
    let mut bytes = Vec::new();
    file.take(max as u64).read_to_end(&mut bytes).await?;
    Ok(bytes)
}

/// [`Detach::size`]: the output file's size; 0 when it is gone.
pub(super) async fn size(files: &JobFiles) -> io::Result<u64> {
    match tokio::fs::metadata(files.output()).await {
        Ok(m) => Ok(m.len()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e),
    }
}

/// [`Detach::cuts`]: the watchdog's count, two bytes a cut.
pub(super) async fn cuts(files: &JobFiles) -> io::Result<Cuts> {
    let marks = match tokio::fs::metadata(cut_count(files)).await {
        Ok(m) => m.len(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
        Err(e) => return Err(e),
    };
    // A cut a kill broke off never ends: once the end is written, it
    // counts as not done.
    Ok(if marks % 2 == 1 && ended(files).await.is_none() {
        Cuts::UnderWay
    } else {
        Cuts::Settled(marks / 2)
    })
}

/// [`Detach::cut`]: an ended job's output from `from` on, after `head`.
pub(super) async fn cut(files: &JobFiles, from: u64, head: &[u8]) -> io::Result<u64> {
    let mut old = tokio::fs::File::open(files.output()).await?;
    old.seek(SeekFrom::Start(from)).await?;
    // Written whole beside it, then renamed over it: a stop part way
    // leaves the old file.
    let part = files.dir().join("output.cut");
    let mut new = tokio::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&part)
        .await?;
    let written = async {
        new.write_all(head).await?;
        let kept = tokio::io::copy(&mut old, &mut new).await?;
        new.flush().await?;
        io::Result::Ok(head.len() as u64 + kept)
    }
    .await;
    let renamed = match written {
        Ok(size) => tokio::fs::rename(&part, files.output())
            .await
            .map(|()| size),
        Err(e) => Err(e),
    };
    if renamed.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
    }
    renamed
}
