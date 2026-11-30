//! [`UnixSocket`]: the session on a Unix socket, for programs on this
//! machine (`haest ctl`); and the client side: [`running_sessions`] lists the served
//! sessions, [`connect_session`] reaches one.
//!
//! The socket is `<dir>/<stream id>.sock`, beside it a discovery file
//! `<dir>/<stream id>.json` ([`SocketDiscovery`]); a stream id that is not a
//! plain file name (empty, `.`, or with a `/`) is refused. The dir is made 0700 and the
//! socket 0600: only the user who runs haest reaches it. A dir too deep for
//! a socket's path (about 100 bytes) has its sockets in
//! `/tmp/haest-<uid>/<hash of the path>.sock` instead, a dir that must be
//! the user's own and 0700; every side works that path out from the dir. Both files go when
//! the transport ends; a run that crashed leaves them, and [`running_sessions`]
//! removes them once nothing answers on the socket.

use std::{
    fs, io,
    io::Write,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};

use haest_session::{BackendRef, Body, Frame, Subscription};
use haest_wire::{Access, Outbound};
use serde::{Deserialize, Serialize};
use tokio::{
    net::{
        UnixListener, UnixStream,
        unix::{OwnedReadHalf, OwnedWriteHalf},
    },
    task::JoinSet,
};

use crate::{
    Attached, Ended, Grant, NdjsonSink, NdjsonSource, Peer, Start, StopFlag, Transport,
    TransportError,
    link::{serve_until, until_closed},
};

/// How long [`running_sessions`] waits for a session's `hello`.
const HELLO_WAIT: Duration = Duration::from_secs(2);

/// How long connections get to write what they hold once the session ended.
const FLUSH_GRACE: Duration = Duration::from_secs(1);

/// A connection to a session's control socket.
pub type UnixPeer = Peer<NdjsonSource<OwnedReadHalf>, NdjsonSink<OwnedWriteHalf>>;

/// The session on a Unix socket in a dir the host names. Each connection is
/// served under the same [`Grant`]; none is followed until it asks (`events`).
///
/// ```
/// use haest_core::{Agent, AgentDeps, AgentOptions, SharedDeps, ShutWorkspace, Tools, testing::ScriptedProvider};
/// use haest_session::{Hub, start};
/// use haest_transport::{Grant, UnixSocket, connect_session, running_sessions};
/// use haest_wire::{Origin, Request};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_core::BoxError> {
/// # let dir = std::env::temp_dir().join(format!("hx-doc-{}", std::process::id()));
/// let model = ScriptedProvider::new([]);
/// let deps = AgentDeps::new(SharedDeps::new(model.resolver(), "/", ShutWorkspace), Tools::new(), "");
/// let session = start(Agent::new(deps, AgentOptions::new("scripted:m")), Hub::new("s1"));
///
/// let attached = UnixSocket::new(&dir).attach(session, Grant::watch(Origin::Agent))?;
///
/// // Another program finds it and asks.
/// let found = running_sessions(&dir).await;
/// assert_eq!(found[0].discovery.sid, "s1");
/// let mut peer = connect_session(&dir, "s1").await?;
/// let now = peer.call(Request::Snapshot, |_| {}).await?.ok_or("a snapshot has a result")?;
/// assert_eq!(now["model"], "scripted:m");
///
/// attached.detach();
/// # let _ = std::fs::remove_dir_all(&dir);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct UnixSocket {
    dir: PathBuf,
}

impl UnixSocket {
    /// Sockets in `dir` (made, and made 0700, when the transport attaches).
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
}

/// What a session's discovery file says: where its socket is and what it
/// allows. The model and the session id come from the `hello` (they change).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SocketDiscovery {
    /// The stream's id; the socket and the file are named after it.
    pub sid: String,
    /// The process that serves it.
    pub pid: u32,
    /// When the session started, ms since the Unix epoch.
    pub started_ms: u64,
    /// What a connection may do.
    pub access: Access,
    /// The socket.
    pub socket: PathBuf,
}

/// [`UnixSocket::attach`].
impl Transport for UnixSocket {
    fn attach(
        self,
        backend: impl Into<BackendRef>,
        grant: Grant,
    ) -> Result<Attached, TransportError> {
        UnixSocket::attach(self, backend, grant)
    }
}

impl UnixSocket {
    /// Serve `backend` under `grant` on `<dir>/<stream id>.sock`, with its
    /// discovery file beside it, on a task of its own (in the current tokio
    /// runtime), as [`Transport::attach`] does.
    ///
    /// # Errors
    ///
    /// [`TransportError`] when the dir, the socket or the discovery file
    /// cannot be made, or a live session already holds the socket
    /// ([`InUse`](TransportError::InUse)), and
    /// [`StreamId`](TransportError::StreamId) when the backend's stream id is
    /// not a plain file name (empty, `.`, or with a `/` or a NUL): nothing
    /// is made then.
    pub fn attach(
        self,
        backend: impl Into<BackendRef>,
        grant: Grant,
    ) -> Result<Attached, TransportError> {
        let backend: BackendRef = backend.into();
        let meta = backend.meta();
        // Both files are named after it, and removed when the transport ends.
        // `.` names `..json`, whose `with_extension` is the dir's parent.
        if matches!(meta.sid.as_str(), "" | ".") || meta.sid.contains(['/', '\0']) {
            return Err(TransportError::StreamId(meta.sid));
        }
        private_dir(&self.dir)?;
        let file = self.dir.join(format!("{}.json", meta.sid));
        let socket = socket_of(&file).map_err(|e| at("place the socket of", &file, e))?;
        clear_stale(&socket)?;
        let listener = UnixListener::bind(&socket).map_err(|e| at("bind", &socket, e))?;
        // From here on, a failure removes what was made.
        let mut files = Files(vec![socket.clone()]);
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))
            .map_err(|e| at("make private", &socket, e))?;
        // Bound as the host named it (a relative path may fit a socket
        // address where its absolute one would not); the discovery file
        // says where it is from any directory.
        let discovery = SocketDiscovery {
            sid: meta.sid,
            pid: meta.pid,
            started_ms: meta.started_ms,
            access: grant.access,
            socket: std::path::absolute(&socket).unwrap_or(socket),
        };
        files.0.push(file.clone());
        write_private(&file, &discovery)?;
        let closed = backend.subscribe(u64::MAX);
        let detached = StopFlag::default();
        let accepting = accept(listener, files, backend, grant, closed, detached.clone());
        Ok(Attached::stopping(tokio::spawn(accepting), detached))
    }
}

/// How long the accept loop waits after a failed accept, so an error that
/// lasts cannot spin it.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// Serve every connection until the conversation ends; then the files go.
/// A failed accept ends nothing: the listener is still good (the process
/// out of descriptors for a moment, a client gone before it was accepted),
/// so the loop pauses and accepts again. A connection whose `serve`
/// panicked (the host's backend has a bug) ends the transport with that
/// panic, which [`Attached::ended`] raises again for the host. After the
/// conversation ended, while the connections get their last second, the
/// first such panic is kept and raised once they are done.
async fn accept(
    listener: UnixListener,
    files: Files,
    backend: BackendRef,
    grant: Grant,
    closed: Subscription,
    detached: StopFlag,
) -> Ended {
    let _files = files;
    let ended = until_closed(closed);
    tokio::pin!(ended);
    let mut conns = JoinSet::new();
    let why = loop {
        tokio::select! {
            conn = listener.accept() => match conn {
                Ok((stream, _)) => {
                    let (read, write) = stream.into_split();
                    let (source, sink) = (NdjsonSource::new(read), NdjsonSink::new(write));
                    let detached = detached.clone();
                    let start = Start::default();
                    conns.spawn(serve_until(backend.clone(), grant, start, source, sink, detached));
                }
                Err(_) => tokio::time::sleep(ACCEPT_PAUSE).await,
            },
            joined = conns.join_next(), if !conns.is_empty() => {
                if let Some(Err(e)) = joined
                    && e.is_panic()
                {
                    std::panic::resume_unwind(e.into_panic());
                }
            }
            () = &mut ended => break Ended::Closed,
        }
    };
    drop(listener);
    let mut panicked = None;
    let _ = tokio::time::timeout(FLUSH_GRACE, async {
        while let Some(joined) = conns.join_next().await {
            if let Err(e) = joined
                && e.is_panic()
            {
                panicked.get_or_insert(e.into_panic());
            }
        }
    })
    .await;
    if let Some(panic) = panicked {
        std::panic::resume_unwind(panic);
    }
    why
}

/// A session found in a control dir: its discovery file and the `hello` it
/// answered with.
#[derive(Debug, Clone)]
pub struct RunningSession {
    /// Its discovery file.
    pub discovery: SocketDiscovery,
    /// Its `hello`: the session id and the model now.
    pub hello: Frame,
}

impl RunningSession {
    /// The model now, `provider:model`.
    pub fn model_spec(&self) -> &str {
        match &self.hello.body {
            Body::Wire(Outbound::Hello { model_spec, .. }) => model_spec,
            _ => "",
        }
    }

    /// The session file's id now.
    pub fn session(&self) -> &str {
        match &self.hello.body {
            Body::Wire(Outbound::Hello { session, .. }) => session,
            _ => "",
        }
    }
}

/// The sessions served in `dir`, oldest first: each one whose socket answers.
/// A discovery file whose socket nothing answers on (its run crashed) is
/// removed, with its socket; one that does not say hello in time is skipped.
///
/// Only files the transport makes are dialed or removed: the socket must be
/// the one beside its discovery file (`<stream id>.sock`), and the
/// connection refused or the socket gone. Any other failure (too many open
/// files) skips the entry and keeps its files, and a discovery file naming
/// some other path is skipped and kept. `dir` may be relative to the working
/// directory: the socket is dialed beside the file as `dir` spells it.
pub async fn running_sessions(dir: &Path) -> Vec<RunningSession> {
    let mut found = Vec::new();
    for (file, discovery) in discoveries(dir) {
        let Ok(socket) = socket_of(&file) else {
            continue;
        };
        match UnixStream::connect(&socket).await {
            Err(e) => {
                let dead = matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
                );
                if dead {
                    let _ = fs::remove_file(&socket);
                    let _ = fs::remove_file(&file);
                }
            }
            Ok(stream) => {
                let (read, write) = stream.into_split();
                let hello = Peer::start(NdjsonSource::new(read), NdjsonSink::new(write));
                if let Ok(Ok(peer)) = tokio::time::timeout(HELLO_WAIT, hello).await {
                    let hello = peer.hello().clone();
                    found.push(RunningSession { discovery, hello });
                }
            }
        }
    }
    found.sort_by_key(|r| r.discovery.started_ms);
    found
}

/// Connect to the session in `dir` whose stream id is `id`, or starts with it
/// when only one does. Its socket is the one beside its discovery file
/// (`<stream id>.sock`); a discovery file that names another is not a
/// session served here.
///
/// # Errors
///
/// [`TransportError::NoSession`] when none matches, [`TransportError::Ambiguous`]
/// when several do, or the connection failed.
pub async fn connect_session(dir: &Path, id: &str) -> Result<UnixPeer, TransportError> {
    let all = discoveries(dir);
    let exact = all.iter().find(|(_, d)| d.sid == id);
    let file = if let Some((file, _)) = exact {
        file
    } else {
        let mut matches = all.iter().filter(|(_, d)| d.sid.starts_with(id));
        match (matches.next(), matches.next()) {
            (Some((file, _)), None) => file,
            (None, _) => return Err(TransportError::NoSession(id.into())),
            (Some(_), Some(_)) => return Err(TransportError::Ambiguous(id.into())),
        }
    };
    let socket = socket_of(file).map_err(|e| at("find the socket of", file, e))?;
    let stream = UnixStream::connect(&socket)
        .await
        .map_err(|e| at("connect to", &socket, e))?;
    let (read, write) = stream.into_split();
    Peer::start(NdjsonSource::new(read), NdjsonSink::new(write)).await
}

/// Every discovery file in `dir` that reads and is the transport's own, with
/// its path: its socket is the one beside it, so what a file says is never
/// a path to dial or remove somewhere else.
fn discoveries(dir: &Path) -> Vec<(PathBuf, SocketDiscovery)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| {
            let discovery: SocketDiscovery = serde_json::from_slice(&fs::read(&p).ok()?).ok()?;
            beside(&p, &discovery.socket).then_some((p, discovery))
        })
        .collect()
}

/// `socket` is the discovery file `file`'s own ([`socket_of`]: beside it,
/// or in the short dir): the same path, or the same name in the same
/// directory however each path spells it (one relative to the working
/// directory, the other absolute). The directories are compared on disk,
/// device and inode.
fn beside(file: &Path, socket: &Path) -> bool {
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
fn socket_of(file: &Path) -> io::Result<PathBuf> {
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

/// `dir`, there and the user's own (0700).
fn private_dir(dir: &Path) -> Result<(), TransportError> {
    fs::create_dir_all(dir).map_err(|e| at("create", dir, e))?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
        .map_err(|e| at("make private", dir, e))
}

/// A socket left at `socket`: refused when a running session still answers
/// on it, else removed (its run crashed).
fn clear_stale(socket: &Path) -> Result<(), TransportError> {
    if fs::symlink_metadata(socket).is_err() {
        return Ok(());
    }
    if std::os::unix::net::UnixStream::connect(socket).is_ok() {
        return Err(TransportError::InUse(socket.into()));
    }
    fs::remove_file(socket).map_err(|e| at("remove", socket, e))
}

/// `value` as JSON at `path`, 0600, whole or not at all.
fn write_private(path: &Path, value: &SocketDiscovery) -> Result<(), TransportError> {
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_vec_pretty(value).map_err(TransportError::Encode)?;
    let write = || -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(&body)?;
        fs::rename(&tmp, path)
    };
    write().map_err(|e| at("write", path, e))
}

/// `what` (a verb) failed on `path`.
fn at(what: &'static str, path: &Path, source: std::io::Error) -> TransportError {
    TransportError::Path {
        what,
        path: path.into(),
        source,
    }
}

/// Files removed when dropped: the socket and the discovery file go when
/// the transport ends, however it ends.
struct Files(Vec<PathBuf>);

impl Drop for Files {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests;
