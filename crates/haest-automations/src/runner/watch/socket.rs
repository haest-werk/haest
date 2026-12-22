//! A Unix socket each line of which is an event.

use std::{
    fs, io,
    os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::AtomicUsize,
};

use tokio::{
    net::{UnixListener, UnixStream},
    task::JoinSet,
};

use super::super::{Lines, process::each_line};

/// The most programs that write at one time; the next waits its turn.
const MAX_WRITERS: usize = 64;

/// Make a socket at `path` and hand on every line written to it.
pub(super) async fn listen(path: &Path, lines: &Lines) -> io::Result<i32> {
    let (listener, _removed) = bind(path).await?;
    let mut writers = JoinSet::new();
    loop {
        tokio::select! {
            came = listener.accept(), if writers.len() < MAX_WRITERS => {
                let (stream, lines) = (came?.0, lines.clone());
                writers.spawn(async move { each_line(stream, &lines, &AtomicUsize::new(0)).await });
            }
            Some(_) = writers.join_next() => {}
        }
    }
}

/// A socket of ours, by its place and its number: gone with this.
struct Made(PathBuf, u64);

impl Drop for Made {
    fn drop(&mut self) {
        // Another program may have put its own there since.
        if fs::symlink_metadata(&self.0).is_ok_and(|at| at.ino() == self.1) {
            let _ = fs::remove_file(&self.0);
        }
    }
}

/// It gets its place once only this user may write to it. One that nobody
/// listens to any more is replaced.
async fn bind(path: &Path) -> io::Result<(UnixListener, Made)> {
    let taken = |why: &str| {
        let why = format!("{}: {why}", path.display());
        Err(io::Error::new(io::ErrorKind::AddrInUse, why))
    };
    match fs::symlink_metadata(path) {
        Ok(there) if !there.file_type().is_socket() => {
            return taken("there is a file there that is no socket");
        }
        Ok(_) if UnixStream::connect(path).await.is_ok() => {
            return taken("another program listens there");
        }
        _ => {}
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}", std::process::id()));
    let new = path.with_file_name(name);
    let _ = fs::remove_file(&new);
    let listener = UnixListener::bind(&new)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
    let mut made = Made(new, 0);
    fs::set_permissions(&made.0, fs::Permissions::from_mode(0o600))?;
    made.1 = fs::symlink_metadata(&made.0)?.ino();
    fs::rename(&made.0, path)?;
    made.0 = path.to_path_buf();
    Ok((listener, made))
}
