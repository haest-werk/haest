//! [`DurableSession`]: one conversation's durable turns over its session file.

use std::{io, path::PathBuf};

use haest_core::{
    fs::FsRef,
    run::{RecordError, ReplayedRun, RunKey, RunStore, RunStoreRef, last_session_run},
    session::{SessionRecord, SessionSinkRef},
};

use crate::{SessionRunStore, Waiting, Woken};

/// Attempts at reading a wake back after recording it, before memory
/// takes the write as the truth (T91).
const READ_BACK_ATTEMPTS: usize = 3;

/// Why recording a wake failed: the states own their variants,
/// never disguised as a disk failure (T91).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Wake {
    /// The wait is already woken in the file.
    #[error("the wait is already woken")]
    AlreadyWoken,
    /// Nothing waits.
    #[error("nothing waits")]
    NotWaiting,
    /// The wait is for another event, or only for a time.
    #[error("the wait is for {}, not the event \"{event}\"", waits_for.as_deref().map_or_else(|| "a time".to_string(), |e| format!("the event \"{e}\"")))]
    OtherEvent {
        /// The event sent.
        event: String,
        /// The one it waits for; None when it waits only for a time.
        waits_for: Option<String>,
    },
    /// The write reported failure and the file cannot be read to
    /// tell whether it landed: whether the wake was taken is
    /// unknown.
    #[error("the wake may or may not be recorded: the session file cannot be read")]
    Unknown,
    /// The record could not be written, or the file does not show
    /// the wait ended after.
    #[error(transparent)]
    Write(#[from] RecordError),
}

/// A wake read back from the file: shown as woken or not, or
/// unreadable after every attempt.
enum ReadBack {
    Shown(bool),
    Unreadable,
}

/// One conversation's durable turns: the [`SessionRunStore`] over its
/// session file, the key each turn runs under (`<session id>/<n>`, one
/// more than the highest the file names), and the run a resume goes on
/// with.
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
    /// The highest turn number taken: the next one's is one more.
    turns: u64,
    unfinished: Option<RunKey>,
    waiting: Option<Waiting>,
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
            waiting: None,
        };
        session.read().await?;
        Ok(session)
    }

    /// The store the turns are kept in: the agent's run store.
    pub fn store(&self) -> &SessionRunStore {
        &self.store
    }

    /// The last durable turn, when it never ended (a kill, a crash, an
    /// error, or a host that suspended it stopped it; the human's interrupt
    /// ends it) and does not wait: what a resume goes on with. One whose
    /// input never landed never began, and is not one.
    pub fn unfinished(&self) -> Option<&RunKey> {
        self.unfinished.as_ref()
    }

    /// [`unfinished`](Self::unfinished), taken: the host goes on with it now.
    pub fn take_unfinished(&mut self) -> Option<RunKey> {
        self.unfinished.take()
    }

    /// What the last durable turn waits for, when it waits: a resume goes on
    /// with it once it is [due](Waiting::due).
    pub fn waiting(&self) -> Option<&Waiting> {
        self.waiting.as_ref()
    }

    /// [`waiting`](Self::waiting), taken: the host goes on with it now.
    pub fn take_waiting(&mut self) -> Option<Waiting> {
        self.waiting.take()
    }

    /// The turn `key` just ended waiting: what it waits for, as the file
    /// says, which [`waiting`](Self::waiting) gives from now on. None (and
    /// nothing waits) when the file says it does not wait after all.
    ///
    /// # Errors
    ///
    /// The file system's, reading the file.
    pub async fn waits(&mut self, key: &RunKey) -> io::Result<Option<&Waiting>> {
        let run = self.store.load(key).await?;
        self.waiting = run.as_ref().and_then(Waiting::of);
        Ok(self.waiting.as_ref())
    }

    /// Record `woken` on the waiting run and read it back as woken.
    /// The file is the truth: a record the file shows was taken
    /// however its write reported (an append that landed whole but
    /// reported failure, its newline lost), and one the file shows
    /// absent was not. Memory holding nothing reloads from the file
    /// first (a failed arming read can leave a waiting run only
    /// there), and a failed sync refuses as unknown before anything
    /// is written: an earlier wake may already be in the file, and
    /// writing blind could add a second. A read back that keeps
    /// failing after a landed write notes the write in memory
    /// instead of leaving the turn waiting against the file; after
    /// a failed write the same unreadable file means the outcome is
    /// unknown ([`Wake::Unknown`], T91).
    ///
    /// # Errors
    ///
    /// [`Wake`] in its variants: [`Wake::NotWaiting`],
    /// [`Wake::AlreadyWoken`] and [`Wake::OtherEvent`] for the
    /// states, [`Wake::Unknown`] when the file cannot be read to
    /// tell (before writing, or after a failed write),
    /// [`Wake::Write`] when the record could not be written or the
    /// file does not show it after.
    pub async fn wake(&mut self, woken: Woken) -> Result<(), Wake> {
        // Nothing waits in memory: the file may still hold a
        // waiting run (the arming read at the last turn's end
        // failed, leaving memory empty). Reload before answering
        // not-waiting; an unreadable file is unknown, not empty.
        if self.waiting.is_none() && self.read().await.is_err() {
            return Err(Wake::Unknown);
        }
        let Some(waiting) = self.waiting.clone() else {
            return Err(Wake::NotWaiting);
        };
        if waiting.woken {
            return Err(Wake::AlreadyWoken);
        }
        // Sync memory with the file: a wake already there is not
        // this write's, and must not make a failed write look
        // landed. A failed sync writes nothing: whether an earlier
        // wake is in the file is then unknown.
        if self.waits(&waiting.run).await.is_err() {
            return Err(Wake::Unknown);
        }
        let Some(waiting) = self.waiting.clone() else {
            return Err(Wake::NotWaiting);
        };
        if waiting.woken {
            return Err(Wake::AlreadyWoken);
        }
        if let Woken::Event { event, .. } = &woken
            && !waiting.waits_for(event)
        {
            return Err(Wake::OtherEvent {
                event: event.clone(),
                waits_for: waiting.event.clone(),
            });
        }
        let store = RunStoreRef::new(self.store.clone());
        match waiting.wake(&store, woken).await {
            Ok(()) => match self.read_back(&waiting.run).await {
                ReadBack::Shown(true) => Ok(()),
                ReadBack::Shown(false) => Err(Wake::Write(RecordError::Write(io::Error::other(
                    "the wait's end is not in the session file",
                )))),
                ReadBack::Unreadable => {
                    self.note_woken();
                    Ok(())
                }
            },
            Err(e) => match self.read_back(&waiting.run).await {
                ReadBack::Shown(true) => Ok(()),
                ReadBack::Unreadable => Err(Wake::Unknown),
                ReadBack::Shown(false) => Err(Wake::Write(e)),
            },
        }
    }

    /// `key` read back, retrying a failed read: shown as woken or
    /// not, or unreadable after every attempt (whether the record is
    /// there is then unknown).
    async fn read_back(&mut self, key: &RunKey) -> ReadBack {
        for _ in 0..READ_BACK_ATTEMPTS {
            if let Ok(shown) = self.waits(key).await {
                return ReadBack::Shown(shown.is_some_and(|w| w.woken));
            }
        }
        ReadBack::Unreadable
    }

    /// Memory notes the recorded write as the truth (see
    /// [`wake`](Self::wake)).
    fn note_woken(&mut self) {
        if let Some(waiting) = &mut self.waiting {
            waiting.woken = true;
        }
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
        self.waiting = None;
    }

    /// The file's durable turns: how many, and the last one if it never
    /// ended: what it waits for, or that it stopped part way.
    async fn read(&mut self) -> io::Result<()> {
        let text = self.store.text().await?;
        self.turns = turns_in(&text);
        // A run whose input never landed (the process died right after its
        // `run` record) never began: no turn to go on with, and the next
        // turn takes the next key.
        let open = |run: &ReplayedRun| run.end.is_none() && !run.messages.is_empty();
        let Some(last) = last_session_run(&text).filter(open) else {
            return Ok(());
        };
        match Waiting::of(&last) {
            Some(waiting) => self.waiting = Some(waiting),
            None => self.unfinished = Some(last.key),
        }
        Ok(())
    }
}

/// The highest turn number the `run` records in `text` name (a key's last
/// part, `<session id>/<n>`): the next key takes the one after it. A key
/// taken and never written (a turn that never began) leaves a gap, never a
/// later key that names a run the file holds.
fn turns_in(text: &str) -> u64 {
    let number = |key: &RunKey| key.as_str().rsplit_once('/')?.1.parse::<u64>().ok();
    text.split('\n')
        .filter(|line| line.contains("\"run\""))
        .filter_map(|line| match serde_json::from_str(line) {
            Ok(SessionRecord::Run { key, .. }) => number(&key),
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};

    use haest_core::{
        MemFs,
        session::{JsonlSessionFile, SessionSink},
    };

    use super::*;

    /// T57 round 3 N1: a key taken and never written (a turn that never
    /// began) leaves a gap in the file's numbering; the next process's key
    /// comes after the highest the file names, never one it already holds.
    #[tokio::test]
    async fn the_next_key_comes_after_the_highest_in_the_file() {
        let fs = FsRef::new(MemFs::new());
        let file = Arc::new(JsonlSessionFile::new(fs.clone(), "/data", "s1").unwrap());
        file.create("s1", Path::new("/p"), 0).await.unwrap();
        for n in [1, 3] {
            file.append(&SessionRecord::Run {
                t: n,
                key: RunKey::new(format!("s1/{n}")),
                input_hash: "0f".into(),
                base: 0,
            });
        }
        file.flush().await.unwrap();
        let mut durable = DurableSession::open(fs, file.path(), file.clone(), "s1")
            .await
            .unwrap();
        assert_eq!(durable.next_key().as_str(), "s1/4");
    }

    /// RS-PUB-6: the wake future runs across await points on spawned
    /// tasks, so it must stay `Send` (compile-only; the future is
    /// dropped unpolled).
    #[tokio::test]
    async fn the_wake_future_is_send() {
        fn assert_send<F: Send>(_: F) {}
        async fn wake_once(session: &mut DurableSession, woken: Woken) -> Result<(), Wake> {
            session.wake(woken).await
        }
        let fs = FsRef::new(MemFs::new());
        let file = Arc::new(JsonlSessionFile::new(fs.clone(), "/data", "s1").unwrap());
        file.create("s1", Path::new("/p"), 0).await.unwrap();
        let mut durable = DurableSession::open(fs, file.path(), file.clone(), "s1")
            .await
            .unwrap();
        assert_send(wake_once(&mut durable, Woken::Message));
    }
}
