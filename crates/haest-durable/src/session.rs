//! [`DurableSession`]: one conversation's durable turns over its session file.

use std::{io, path::PathBuf};

use haest_core::{
    fs::FsRef,
    run::{RunKey, last_session_run},
    session::{SessionRecord, SessionSinkRef},
};

use crate::SessionRunStore;

/// One conversation's durable turns: the [`SessionRunStore`] over its
/// session file, the key each turn runs under (`<session id>/<n>`, the
/// file's n-th durable turn), and the run a resume goes on with.
///
/// A host runs each turn with
/// [`Agent::run_durable`](haest_core::Agent::run_durable) under
/// [`next_key`](Self::next_key), on an agent whose run store is
/// [`store`](Self::store); on a resumed session it first goes on with
/// [`unfinished`](Self::unfinished) through
/// [`Agent::resume_durable`](haest_core::Agent::resume_durable).
///
/// # Examples
///
/// ```
/// use std::{path::Path, sync::Arc};
///
/// use haest_core::{FsRef, MemFs, session::{JsonlSessionFile, SessionSink}};
/// use haest_durable::DurableSession;
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_core::BoxError> {
/// let fs = FsRef::new(MemFs::new());
/// let file = Arc::new(JsonlSessionFile::new(fs.clone(), "/data", "s1")?);
/// file.create("s1", Path::new("/p"), 0).await?;
///
/// let mut durable = DurableSession::open(fs, file.path(), file.clone(), "s1").await?;
/// assert!(durable.unfinished().is_none(), "a new session has no turn to go on with");
/// assert_eq!(durable.next_key().as_str(), "s1/1");
/// assert_eq!(durable.next_key().as_str(), "s1/2");
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct DurableSession {
    store: SessionRunStore,
    session_id: String,
    /// The durable turns the file holds: the next one's index is one more.
    turns: u64,
    unfinished: Option<RunKey>,
}

impl DurableSession {
    /// The session `session_id` whose file is at `path`, read through `fs`
    /// and written through `sink` (the file's own writer): how many durable
    /// turns it holds, and its last one when that never ended. A file that
    /// is not there yet is a new session.
    ///
    /// # Errors
    ///
    /// The file system's, reading the file.
    pub async fn open(
        fs: impl Into<FsRef>,
        path: impl Into<PathBuf>,
        sink: impl Into<SessionSinkRef>,
        session_id: &str,
    ) -> io::Result<Self> {
        let store = SessionRunStore::new(fs, path, sink);
        let mut session = Self {
            store,
            session_id: session_id.to_string(),
            turns: 0,
            unfinished: None,
        };
        session.read().await?;
        Ok(session)
    }

    /// The store the turns are kept in: the agent's run store.
    pub fn store(&self) -> &SessionRunStore {
        &self.store
    }

    /// The last durable turn, when it never ended (a kill, a crash, an
    /// error or an interrupt stopped it): what a resume goes on with.
    pub fn unfinished(&self) -> Option<&RunKey> {
        self.unfinished.as_ref()
    }

    /// [`unfinished`](Self::unfinished), taken: the host goes on with it now.
    pub fn take_unfinished(&mut self) -> Option<RunKey> {
        self.unfinished.take()
    }

    /// The key the next turn runs under: `<session id>/<n>`.
    pub fn next_key(&mut self) -> RunKey {
        self.turns += 1;
        RunKey::new(format!("{}/{}", self.session_id, self.turns))
    }

    /// A fresh session from now on (the human's /clear): its file at `path`,
    /// written through `sink`, with no turns yet.
    pub fn switch(
        &mut self,
        path: impl Into<PathBuf>,
        sink: impl Into<SessionSinkRef>,
        session_id: &str,
    ) {
        self.store.set_file(path, sink);
        self.session_id = session_id.to_string();
        self.turns = 0;
        self.unfinished = None;
    }

    /// The file's durable turns: how many, and the last one if it never ended.
    async fn read(&mut self) -> io::Result<()> {
        let text = self.store.text().await?;
        self.turns = turns_in(&text);
        self.unfinished = last_session_run(&text)
            .filter(|run| run.end.is_none())
            .map(|run| run.key);
        Ok(())
    }
}

/// How many `run` records `text` holds.
fn turns_in(text: &str) -> u64 {
    text.split('\n')
        .filter(|line| line.contains("\"run\""))
        .filter(|line| matches!(serde_json::from_str(line), Ok(SessionRecord::Run { .. })))
        .count() as u64
}
