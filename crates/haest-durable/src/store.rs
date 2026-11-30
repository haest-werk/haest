//! [`SessionRunStore`]: durable runs kept in the conversation's own session
//! file.

use std::{
    fmt, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use async_trait::async_trait;
use haest_core::{
    fs::FsRef,
    run::{ReplayedRun, RunKey, RunStore, replay_session_run},
    session::{SessionRecord, SessionSink, SessionSinkRef},
};

/// The file a store reads and the sink it writes through.
#[derive(Clone)]
struct File {
    path: PathBuf,
    sink: SessionSinkRef,
}

/// A [`RunStore`] that keeps durable runs in the conversation's own session
/// file: their `run`, `turn` and `run_end` records go in beside the ones the
/// file has, and a reader that does not know them skips them.
///
/// The run's messages are the conversation's own `message` records: the
/// host writes every message to the same file through
/// [`AgentHooks::on_message`](haest_core::AgentHooks::on_message), so this
/// store's sinks pass every record on but `message` (it would be there
/// twice). `sink` is the file's own writer (a
/// [`JsonlSessionFile`](haest_core::session::JsonlSessionFile)), so a run's
/// records and the conversation's land in one order, and a flush before a
/// tool's side effects covers both. `load` flushes it, reads the file through
/// `fs` and rebuilds the run with
/// [`replay_session_run`](haest_core::run::replay_session_run).
///
/// Cheap to clone: the clones are the one store, and
/// [`set_file`](Self::set_file) moves every one of them to another session.
///
/// # Examples
///
/// ```
/// use std::{path::Path, sync::Arc};
///
/// use haest_core::{
///     Agent, AgentDeps, AgentHooks, AgentOptions, FsRef, LoopEvent, MemFs, Message, SharedDeps,
///     ShutWorkspace, Tools, now_ms,
///     run::{RunKey, Served},
///     session::{JsonlSessionFile, SessionRecord, SessionSink},
///     testing::{ScriptedProvider, text_answer},
/// };
/// use haest_durable::SessionRunStore;
///
/// /// The host's hooks: every message to the session file.
/// struct Saves(Arc<JsonlSessionFile>);
///
/// impl AgentHooks for Saves {
///     fn on_message(&self, message: &Message) {
///         self.0.append(&SessionRecord::Message { t: now_ms(), message: message.clone() });
///     }
/// }
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_core::BoxError> {
/// let fs = FsRef::new(MemFs::new());
/// let file = Arc::new(JsonlSessionFile::new(fs.clone(), "/data", "s1")?);
/// file.create("s1", Path::new("/project"), 0).await?;
/// let store = SessionRunStore::new(fs, file.path(), file.clone());
///
/// let provider = ScriptedProvider::new([text_answer("done")]);
/// let shared = SharedDeps::new(provider.resolver(), "/", ShutWorkspace)
///     .with_hooks(Saves(file.clone()))
///     .with_run_store(store);
/// let deps = AgentDeps::new(shared, Tools::new(), "");
/// let mut agent = Agent::new(deps, AgentOptions::new("scripted:m"));
/// let key = RunKey::new("s1/1");
/// agent.run_durable(&key, "go", &mut Vec::<LoopEvent>::new()).await?;
///
/// // The same file, the same key: the run ended, so its result comes back.
/// let again = agent.run_durable(&key, "go", &mut Vec::<LoopEvent>::new()).await?;
/// assert_eq!((again.served, again.text.as_str()), (Served::Stored, "done"));
/// // The input and the answer are in the file once each.
/// assert_eq!(file.load().await?.messages.len(), 2);
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct SessionRunStore {
    fs: FsRef,
    file: Arc<Mutex<File>>,
}

/// The file it keeps runs in.
impl fmt::Debug for SessionRunStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionRunStore")
            .field("path", &self.file().path)
            .finish_non_exhaustive()
    }
}

impl SessionRunStore {
    /// Runs kept in the session file at `path`, read through `fs` and
    /// written through `sink`, the file's own writer.
    pub fn new(
        fs: impl Into<FsRef>,
        path: impl Into<PathBuf>,
        sink: impl Into<SessionSinkRef>,
    ) -> Self {
        let file = File {
            path: path.into(),
            sink: sink.into(),
        };
        Self {
            fs: fs.into(),
            file: Arc::new(Mutex::new(file)),
        }
    }

    /// Every clone keeps runs in another session file from now on (a
    /// conversation that starts a fresh session). A run's sink handed out
    /// before keeps writing where it did.
    pub fn set_file(&self, path: impl Into<PathBuf>, sink: impl Into<SessionSinkRef>) {
        *lock(&self.file) = File {
            path: path.into(),
            sink: sink.into(),
        };
    }

    /// The session file's path now.
    pub fn path(&self) -> PathBuf {
        self.file().path
    }

    /// The session file's text, once every record written so far has landed;
    /// empty when the file is not there yet.
    ///
    /// # Errors
    ///
    /// The file system's, reading the file.
    pub async fn text(&self) -> io::Result<String> {
        let File { path, sink } = self.file();
        // A record that did not land is not in the text: what is read is
        // what the file holds.
        let _ = sink.flush().await;
        read(&self.fs, &path).await
    }

    fn file(&self) -> File {
        lock(&self.file).clone()
    }
}

/// Held only to copy or replace the two handles, so a poisoned lock is a bug here.
fn lock(file: &Mutex<File>) -> MutexGuard<'_, File> {
    file.lock().expect("the session run store's lock poisoned")
}

/// `path`'s text; empty when it is not there.
async fn read(fs: &FsRef, path: &Path) -> io::Result<String> {
    match fs.read(path).await {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

#[async_trait]
impl RunStore for SessionRunStore {
    fn sink(&self, _key: &RunKey) -> SessionSinkRef {
        RunRecords(self.file().sink).into()
    }

    async fn load(&self, key: &RunKey) -> io::Result<Option<ReplayedRun>> {
        Ok(replay_session_run(&self.text().await?, key))
    }
}

/// A run's records into the session file: all but `message`, which the
/// host's hooks write there already.
struct RunRecords(SessionSinkRef);

#[async_trait]
impl SessionSink for RunRecords {
    fn append(&self, record: &SessionRecord) {
        if !matches!(record, SessionRecord::Message { .. }) {
            self.0.append(record);
        }
    }

    async fn flush(&self) -> io::Result<()> {
        self.0.flush().await
    }
}
