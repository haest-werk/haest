//! A Unix socket each line of which is an event.

use std::{
    fs, io,
    os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::AtomicUsize,
    time::Duration,
};

use rustix::process::geteuid;
use tokio::{
    net::{UnixListener, UnixStream},
    task::JoinSet,
};

use super::{
    super::{Lines, process::each_line},
    LOOK,
};

/// The most programs that write at one time; the next waits its turn.
const MAX_WRITERS: usize = 64;

/// How often to ask whether the one that has the socket is still there: a
/// rule that replaces another waits for the old one to let go of it.
const TRIES: u32 = 20;
const PAUSE: Duration = Duration::from_millis(50);

/// Make a socket at `path` and hand on every line written to it.
pub(super) async fn listen(path: &Path, lines: &Lines) -> io::Result<()> {
    let (listener, made) = bind(path).await?;
    let mut writers = JoinSet::new();
    let mut looks = tokio::time::interval(LOOK);
    loop {
        tokio::select! {
            came = listener.accept(), if writers.len() < MAX_WRITERS => {
                let (stream, lines) = (came?.0, lines.clone());
                if may_write(&stream) {
                    writers.spawn(async move { each_line(stream, &lines, &AtomicUsize::new(0)).await });
                }
            }
            Some(_) = writers.join_next() => {}
            _ = looks.tick() => if !made.is_there() {
                return Err(wrong(path, io::ErrorKind::NotFound, "somebody removed the socket"));
            }
        }
    }
}

/// This user's programs and root's: another's may have come before the
/// socket's mode was set.
fn may_write(stream: &UnixStream) -> bool {
    let uid = stream.peer_cred().map(|who| who.uid());
    uid.is_ok_and(|uid| uid == geteuid().as_raw() || uid == 0)
}

fn wrong(path: &Path, kind: io::ErrorKind, why: &str) -> io::Error {
    io::Error::new(kind, format!("{}: {why}", path.display()))
}

/// A socket of ours, by its place and its number: gone with this.
struct Made(PathBuf, u64);

impl Made {
    /// Another program may have put its own there since.
    fn is_there(&self) -> bool {
        fs::symlink_metadata(&self.0).is_ok_and(|at| at.ino() == self.1)
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        if self.is_there() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

async fn bind(path: &Path) -> io::Result<(UnixListener, Made)> {
    make_way(path).await?;
    let listener = UnixListener::bind(path).map_err(|e| wrong(path, e.kind(), &e.to_string()))?;
    let made = Made(path.to_path_buf(), fs::symlink_metadata(path)?.ino());
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok((listener, made))
}

/// Remove a socket that nobody listens to any more, and nothing else.
async fn make_way(path: &Path) -> io::Result<()> {
    use io::ErrorKind::{AddrInUse, ConnectionRefused, NotFound};
    for _ in 0..TRIES {
        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == NotFound => return Ok(()),
            Err(error) => return Err(wrong(path, error.kind(), &error.to_string())),
            Ok(there) if !there.file_type().is_socket() => {
                return Err(wrong(
                    path,
                    AddrInUse,
                    "there is a file there that is no socket",
                ));
            }
            Ok(_) => {}
        }
        match UnixStream::connect(path).await {
            Ok(_) => tokio::time::sleep(PAUSE).await,
            Err(error) if error.kind() == ConnectionRefused => return fs::remove_file(path),
            Err(error) if error.kind() == NotFound => return Ok(()),
            Err(error) => return Err(wrong(path, error.kind(), &error.to_string())),
        }
    }
    Err(wrong(path, AddrInUse, "another program listens there"))
}
