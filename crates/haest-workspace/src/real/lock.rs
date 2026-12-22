//! [`RealFs::try_lock`](super::RealFs): an exclusive `flock(2)` on a file.

use std::{
    fs::{File, TryLockError},
    io,
    os::unix::fs::MetadataExt,
    path::Path,
};

use haest_core::fs::FsLock;

use super::fs::open_file;

/// An exclusive `flock(2)` on the file at `path` (made if missing), held
/// until the lock drops.
pub(super) async fn exclusive(path: &Path) -> io::Result<Option<FsLock>> {
    loop {
        let file = open_to_lock(path).await?.into_std().await;
        match lock_exclusive(&file) {
            // Its last holder removed it after it was opened here: the next
            // one to come would make another, and both would hold `path`.
            Ok(()) if !names(path, &file)? => {}
            Ok(()) => return Ok(Some(FsLock::new(Held(file)))),
            Err(e) if takes_no_locks(&e) => return Ok(None),
            Err(e) => return Err(e),
        }
    }
}

/// Whether `path` is still the open `file`.
fn names(path: &Path, file: &File) -> io::Result<bool> {
    let open = file.metadata()?;
    match std::fs::metadata(path) {
        Ok(now) => Ok((now.dev(), now.ino()) == (open.dev(), open.ino())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// The open file this process locked: unlocked as it drops, then closed.
/// The lock is the open file's, not its descriptor's, and every child this
/// process spawns (from any thread) shares the open file from its fork
/// until its exec closes it (it is opened close-on-exec). Closed alone, the
/// file would stay locked until each child started meanwhile has started
/// its program, and the next holder would be refused.
struct Held(File);

impl Drop for Held {
    fn drop(&mut self) {
        // One that fails leaves the lock to the close, as before.
        let _ = self.0.unlock();
    }
}

/// `path` opened to lock, made when it is not there yet (a new session is
/// held before its file is written).
async fn open_to_lock(path: &Path) -> io::Result<tokio::fs::File> {
    match open_existing(path).await {
        Err(e) if e.kind() == io::ErrorKind::NotFound => match make(path).await {
            // Another holder made it meanwhile.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => open_existing(path).await,
            made => made,
        },
        opened => opened,
    }
}

/// `path` opened to read and write: an NFS client takes an exclusive
/// `flock` as a write lock on the server, and refuses it on a file opened
/// only to read (EBADF on Linux, EIO on macOS). Where the file or its mount
/// may not be written (a file made 0400, a read-only mount), it is opened
/// only to read, which a local disk locks all the same.
async fn open_existing(path: &Path) -> io::Result<tokio::fs::File> {
    match open_file(path, true).await {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
            ) =>
        {
            open_file(path, false).await
        }
        opened => opened,
    }
}

/// A new, empty file at `path` for its owner alone (0600), opened to read
/// and write; `AlreadyExists` when anything is there, a link included, so
/// it is always a file of its own.
async fn make(path: &Path) -> io::Result<tokio::fs::File> {
    tokio::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .await
}

/// Lock `file` for this open file alone, without waiting (`flock(2)`, which
/// the system drops with the process): `WouldBlock` when another open file
/// of it (in this process or another) holds the lock.
fn lock_exclusive(file: &File) -> io::Result<()> {
    loop {
        match file.try_lock() {
            Err(TryLockError::Error(e)) if e.kind() == io::ErrorKind::Interrupted => {}
            locked => return locked.map_err(io::Error::from),
        }
    }
}

/// The file system takes no `flock(2)` on this file: it has none (some
/// network file systems), or refuses it on a file opened only to read (an
/// NFS client on Linux, EBADF). A run then goes on with no lock, as it did
/// before haest took one, rather than stop.
fn takes_no_locks(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::Unsupported
        || matches!(e.raw_os_error(), Some(libc::ENOLCK | libc::EBADF))
}

#[cfg(test)]
mod tests;
