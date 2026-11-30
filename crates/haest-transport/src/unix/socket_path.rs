//! Where a control socket is: beside its discovery file, or, when that
//! path is too long for a socket address, in a short dir of the user's own.

use std::{
    fs, io,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt},
    },
    path::{Path, PathBuf},
};

/// `socket` is the discovery file `file`'s own ([`socket_of`]: beside it,
/// or in the short dir): the same path, or the same name in the same
/// directory however each path spells it (one relative to the working
/// directory, the other absolute). The directories are compared on disk,
/// device and inode.
pub(super) fn beside(file: &Path, socket: &Path) -> bool {
    let Ok(own) = socket_of(file) else {
        return false;
    };
    if own == socket {
        return true;
    }
    let dir_of = |path: &Path| {
        let parent = path.parent().filter(|d| !d.as_os_str().is_empty());
        let meta = fs::metadata(parent.unwrap_or(Path::new("."))).ok()?;
        Some((meta.dev(), meta.ino()))
    };
    own.file_name() == socket.file_name() && dir_of(&own).is_some_and(|d| dir_of(socket) == Some(d))
}

/// The most bytes a socket's path may have: `sun_path`, its NUL left out.
const SOCKET_PATH_MAX: usize = if cfg!(any(target_os = "linux", target_os = "android")) {
    107
} else {
    103
};

/// The socket of the discovery file `file` (`<dir>/<stream id>.json`):
/// `<dir>/<stream id>.sock` as `file` spells it, when both that and the
/// dir's real path leave room for it in a socket address; else
/// `/tmp/haest-<uid>/<hash of that real path>.sock` ([`short_dir`]). The
/// one who serves and every reader work it out the same way from the dir,
/// so none dials a path a discovery file merely names.
pub(super) fn socket_of(file: &Path) -> io::Result<PathBuf> {
    let own = file.with_extension("sock");
    let (Some(dir), Some(name)) = (own.parent(), own.file_name()) else {
        return Err(io::Error::other("a discovery file is in a dir"));
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let real = fs::canonicalize(dir)?.join(name);
    let fits = |path: &Path| path.as_os_str().len() <= SOCKET_PATH_MAX;
    // Bound as spelled, reached as spelled or through its real path.
    if fits(&real) && fits(&own) {
        return Ok(own);
    }
    // FNV-1a: the same in every build, unlike std's hasher.
    let hash = (real.as_os_str().as_bytes().iter()).fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    });
    Ok(short_dir(dir)?.join(format!("{hash:016x}.sock")))
}

/// `/tmp/haest-<uid>`, the dir of the sockets of control dirs too deep for
/// a socket's path, `uid` the owner of `control` (the user's own control
/// dir): made 0700 when missing, refused unless it is a dir (not a link)
/// of that user that nobody else may enter, so no other user can stand in
/// for a session there. `/tmp`, never `$TMPDIR`: a reader from another
/// environment works out the same path.
fn short_dir(control: &Path) -> io::Result<PathBuf> {
    let uid = fs::metadata(control)?.uid();
    let dir = PathBuf::from(format!("/tmp/haest-{uid}"));
    match fs::DirBuilder::new().mode(0o700).create(&dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let meta = fs::symlink_metadata(&dir)?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        let why = format!("{} is not this user's own private dir", dir.display());
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, why));
    }
    Ok(dir)
}
