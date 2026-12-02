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
    run::{ReplayedRun, RunKey, RunStore, ToolRecord, replay_run, replay_session_run},
    session::{SessionRecord, SessionSink, SessionSinkRef},
};

mod runs;

use runs::{RunFiles, left_file, own_file, runs_dir};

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
/// # A subagent's run
///
/// A run under one of the session's turns (`<id>/<n>/<rest>`, `<id>` the
/// file's session id: a subagent's run, its turn's key
/// [`child`](RunKey::child) its name) keeps a file of its own,
/// `<id>.d/runs/<rest>.jsonl` ([`dir`](Self::dir)), every record in it, its
/// messages too: they are not the conversation's, and the turn's run in the
/// session file goes on as if it were not there. `load` rebuilds it with
/// [`replay_run`](haest_core::run::replay_run). A run of a session the
/// store kept before ([`set_file`](Self::set_file)) keeps one in that
/// session's dir. Any other key's run is kept in the session file. Its
/// writer is a task of its own, so the store is used inside a tokio
/// runtime.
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
///         self.0.append(&SessionRecord::Message { t: now_ms(), n: None, message: message.clone() });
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
    /// The session files it kept runs in before ([`Self::set_file`]).
    left: Arc<Mutex<Vec<PathBuf>>>,
    /// The writers of the runs with a file of their own.
    runs: RunFiles,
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
            left: Arc::default(),
            runs: RunFiles::default(),
        }
    }

    /// Every clone keeps runs in another session file from now on (a
    /// conversation that starts a fresh session). A run's sink handed out
    /// before keeps writing where it did.
    ///
    /// A run of the session it kept before (its key starts with that
    /// file's id: a subagent of its turn that runs on, or starts one) never
    /// goes into the new file: it keeps a file of its own in the old
    /// session's dir, as a run under its turn did there, so a resume of the
    /// old session reads it with its own. A resume of the old session in
    /// another process while this one still runs its subagents has two
    /// writers on those files: haest does not guard against that.
    pub fn set_file(&self, path: impl Into<PathBuf>, sink: impl Into<SessionSinkRef>) {
        let old = std::mem::replace(
            &mut *lock(&self.file),
            File {
                path: path.into(),
                sink: sink.into(),
            },
        );
        let mut left = lock(&self.left);
        if !left.contains(&old.path) {
            left.push(old.path);
        }
    }

    /// The session file's path now.
    pub fn path(&self) -> PathBuf {
        self.file().path
    }

    /// The session's own dir, beside its file (`<id>.jsonl` -> `<id>.d`):
    /// where what a durable run keeps that is no record goes (a background
    /// job's output). Not made here: whoever writes into it makes it.
    ///
    /// ```
    /// use std::path::Path;
    ///
    /// use std::sync::Arc;
    ///
    /// use haest_core::{FsRef, MemFs, session::JsonlSessionFile};
    /// use haest_durable::SessionRunStore;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), haest_core::BoxError> {
    /// let fs = FsRef::new(MemFs::new());
    /// let file = Arc::new(JsonlSessionFile::new(fs.clone(), "/data", "s1")?);
    /// let store = SessionRunStore::new(fs, file.path(), file.clone());
    /// assert_eq!(store.dir(), Path::new("/data/sessions/s1.d"));
    /// # Ok(())
    /// # }
    /// ```
    pub fn dir(&self) -> PathBuf {
        self.path().with_extension("d")
    }

    /// Every tool record ([`Recorder`](haest_core::run::Recorder)) of every
    /// run kept here: what a host reads back of its tools' state at a resume
    /// (a background job a run started, a subagent). The session file's
    /// first, then each file of a run of its own; each file's in the order
    /// written.
    ///
    /// # Errors
    ///
    /// The file system's, reading the files.
    pub async fn tool_records(&self) -> io::Result<Vec<ToolRecord>> {
        let mut records = tool_records_in(&self.text().await?);
        let _ = self.runs.flush_all().await;
        let dir = runs_dir(&self.dir());
        let mut files = match self.fs.read_dir(&dir).await {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        files.sort_by(|a, b| a.name.cmp(&b.name));
        // Only this store writes there, always `.jsonl`.
        let run_file = |e: &&haest_core::fs::DirEntry| {
            Path::new(&e.name).extension().is_some_and(|x| x == "jsonl")
        };
        for entry in files.iter().filter(run_file) {
            records.extend(tool_records_in(
                &read(&self.fs, &dir.join(&entry.name)).await?,
            ));
        }
        Ok(records)
    }

    /// Once every record of a run with a file of its own written so far
    /// has landed: what a host awaits before it exits, as it flushes the
    /// session file.
    ///
    /// # Errors
    ///
    /// The first record that did not land since the flush before.
    pub async fn flush_runs(&self) -> io::Result<()> {
        self.runs.flush_all().await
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

    /// The file the run `key` keeps of its own, if it keeps one: a run
    /// under one of the session's turns, or any run of a session the store
    /// kept before.
    fn own_file(&self, key: &RunKey) -> Option<PathBuf> {
        let path = self.path();
        if let Some(own) = own_file(&path, &path.with_extension("d"), key) {
            return Some(own);
        }
        let left = lock(&self.left);
        (left.iter())
            .filter(|old| **old != path)
            .find_map(|old| left_file(old, key))
    }
}

/// Held only to copy or replace the two handles (or the files left), so a
/// poisoned lock is a bug here.
fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().expect("the session run store's lock poisoned")
}

/// The `tool_state` records of `text`, one JSON record a line; any other
/// line is skipped.
fn tool_records_in(text: &str) -> Vec<ToolRecord> {
    let tool_state = |line: &&str| line.contains("\"tool_state\"");
    (text.split('\n').filter(tool_state))
        .filter_map(|line| match serde_json::from_str(line) {
            Ok(SessionRecord::ToolState {
                key,
                call_id,
                state,
                t,
            }) => {
                let mut record = ToolRecord::new(key, call_id, state);
                record.t = t;
                Some(record)
            }
            _ => None,
        })
        .collect()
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
    fn sink(&self, key: &RunKey) -> SessionSinkRef {
        match self.own_file(key) {
            Some(path) => self.runs.file(&self.fs, &path).into(),
            None => RunRecords(self.file().sink).into(),
        }
    }

    async fn load(&self, key: &RunKey) -> io::Result<Option<ReplayedRun>> {
        let Some(path) = self.own_file(key) else {
            return Ok(replay_session_run(&self.text().await?, key));
        };
        // What did not land is not in the file: the replay is of what is.
        let _ = self.runs.flush(&path).await;
        Ok(replay_run(&read(&self.fs, &path).await?))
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

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};

    use haest_core::{
        MemFs,
        run::{Recorder, RunStoreRef},
        session::{JsonlSessionFile, SessionSink},
    };
    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn the_tool_records_of_every_run_come_back_in_the_order_written() {
        let fs = FsRef::new(MemFs::new());
        let file = Arc::new(JsonlSessionFile::new(fs.clone(), "/data", "s1").unwrap());
        file.create("s1", Path::new("/p"), 0).await.unwrap();
        let store = SessionRunStore::new(fs, file.path(), file.clone());
        let at = RunStoreRef::new(store.clone());
        let (one, two) = (RunKey::new("s1/1"), RunKey::new("s1/2"));
        let first = Recorder::for_call(&at, &one, "c1");
        first.record(&json!({"step": 1})).await.unwrap();
        file.append(&SessionRecord::Run {
            t: 5,
            key: two.clone(),
            input_hash: "0f".into(),
            base: 0,
        });
        Recorder::for_call(&at, &two, "c2")
            .record(&json!({"step": 2}))
            .await
            .unwrap();
        // A run long over still records (a job it started ended).
        first.record(&json!({"step": 3})).await.unwrap();

        let records = store.tool_records().await.unwrap();
        let steps: Vec<_> = records.iter().map(|r| r.state["step"].clone()).collect();
        assert_eq!(steps, [json!(1), json!(2), json!(3)]);
        assert_eq!(records[0].key, one.effect_key("c1"));
        assert_eq!(records[1].call_id, "c2");
        assert!(
            records.iter().all(|r| r.t > 0),
            "each keeps when it was written"
        );
    }

    /// A store over a fresh session file `s1`, and the file.
    async fn session() -> (SessionRunStore, Arc<JsonlSessionFile>, FsRef) {
        let fs = FsRef::new(MemFs::new());
        let file = Arc::new(JsonlSessionFile::new(fs.clone(), "/data", "s1").unwrap());
        file.create("s1", Path::new("/p"), 0).await.unwrap();
        let store = SessionRunStore::new(fs.clone(), file.path(), file.clone());
        (store, file, fs)
    }

    fn started(key: &RunKey) -> SessionRecord {
        SessionRecord::Run {
            t: 1,
            key: key.clone(),
            input_hash: "0f".into(),
            base: 0,
        }
    }

    fn said(text: &str) -> SessionRecord {
        SessionRecord::Message {
            t: 2,
            n: None,
            message: haest_core::Message::user(text),
        }
    }

    /// A subagent's run sits under its turn's key: it keeps a file of its
    /// own, every record in it (its messages are not the conversation's),
    /// and the turn's run in the session file goes on as if it were not there.
    #[tokio::test]
    async fn a_run_under_a_turn_keeps_a_file_of_its_own_with_every_record() {
        let (store, file, fs) = session().await;
        let (turn, child) = (RunKey::new("s1/1"), RunKey::new("s1/1/helper-1"));
        file.append(&started(&turn));
        file.append(&said("main's input"));
        let sink = store.sink(&child);
        sink.append(&started(&child));
        sink.append(&said("the helper's brief"));
        sink.flush().await.unwrap();
        file.append(&said("main goes on"));

        let own = store.dir().join("runs").join("1%2Fhelper-1.jsonl");
        let text = String::from_utf8(fs.read(&own).await.unwrap()).unwrap();
        assert!(text.contains("the helper's brief"), "{text}");
        let session = store.text().await.unwrap();
        assert!(!session.contains("helper"), "{session}");

        let run = store.load(&child).await.unwrap().expect("the helper's run");
        assert_eq!(
            run.messages,
            [haest_core::Message::user("the helper's brief")]
        );
        let main = store.load(&turn).await.unwrap().expect("main's run");
        assert_eq!(main.messages.len(), 2, "main's run holds its own messages");
        assert!(
            store
                .load(&RunKey::new("s1/1/other"))
                .await
                .unwrap()
                .is_none()
        );
    }

    /// Only a key under one of the session's turns (`<id>/<n>/...`) keeps a
    /// file of its own; any other key stays in the session file.
    #[tokio::test]
    async fn only_a_key_under_a_turn_of_this_session_keeps_a_file_of_its_own() {
        let (store, _file, fs) = session().await;
        for key in ["s1/1", "job-1", "job-1/x", "s2/1/x", "s1/x/y", "s1/1/"] {
            store
                .sink(&RunKey::new(key))
                .append(&started(&RunKey::new(key)));
        }
        store
            .sink(&RunKey::new("s1/2/a/b"))
            .append(&started(&RunKey::new("s1/2/a/b")));
        let session = store.text().await.unwrap();
        for key in ["s1/1", "job-1", "job-1/x", "s2/1/x", "s1/x/y", "s1/1/"] {
            assert!(
                session.contains(&format!("\"key\":\"{key}\"")),
                "{key}: {session}"
            );
        }
        assert!(!session.contains("s1/2/a/b"), "{session}");
        let own = store.dir().join("runs").join("2%2Fa%2Fb.jsonl");
        store.flush_runs().await.unwrap();
        assert!(
            fs.exists(&own).await,
            "a subagent's subagent keeps its own file too"
        );
    }

    /// After a fresh session (/clear), a subagent of the old session's turn
    /// that starts one of its own keeps that run in the old session's dir:
    /// the new session's file holds only its own runs, so its turn's replay
    /// and what a resume of it goes on with are its own.
    #[tokio::test]
    async fn a_run_under_the_old_sessions_turn_stays_out_of_the_new_sessions_file() {
        let (store, file, fs) = session().await;
        let old_dir = store.dir();
        let file2 = Arc::new(JsonlSessionFile::new(fs.clone(), "/data", "s2").unwrap());
        file2.create("s2", Path::new("/p"), 0).await.unwrap();
        store.set_file(file2.path(), file2.clone());
        let turn = RunKey::new("s2/1");
        file2.append(&started(&turn));
        file2.append(&said("main's input in s2"));
        // Old member "a" (run s1/1/a) starts "b" now.
        let child = RunKey::new("s1/1/a/b");
        let sink = store.sink(&child);
        sink.append(&started(&child));
        sink.append(&said("b's brief"));
        sink.flush().await.unwrap();
        // The old turn's own records (a job it started, read) go there too.
        let old_turn = RunKey::new("s1/1");
        Recorder::for_call(&RunStoreRef::new(store.clone()), &old_turn, "c1")
            .record(&json!({"step": "old"}))
            .await
            .unwrap();
        file2.append(&said("main goes on in s2"));

        let text = store.text().await.unwrap();
        assert!(
            !text.contains("s1/1"),
            "the old session's runs went into the new session's file:\n{text}"
        );
        let main = store.load(&turn).await.unwrap().expect("main's run");
        assert_eq!(main.messages.len(), 2, "main's run holds its own messages");
        let again = crate::DurableSession::open(fs.clone(), file2.path(), file2.clone(), "s2")
            .await
            .unwrap();
        assert_eq!(again.unfinished(), Some(&turn));
        let b = store.load(&child).await.unwrap().expect("b's run");
        assert_eq!(b.messages, [haest_core::Message::user("b's brief")]);
        let own = old_dir.join("runs").join("1%2Fa%2Fb.jsonl");
        assert!(fs.exists(&own).await, "b's run is in the old session's dir");
        let path = file.path().to_path_buf();
        let old = SessionRunStore::new(fs.clone(), path, file);
        let steps: Vec<_> = (old.tool_records().await.unwrap().into_iter())
            .map(|r| r.state["step"].clone())
            .collect();
        assert_eq!(
            steps,
            [json!("old")],
            "a resume of the old session reads it"
        );
    }

    /// Two /clears on: the runs of each earlier session stay in that
    /// session's own dir, the newest file holds none of them, and the first
    /// session's records read back in the order they were written.
    #[tokio::test]
    async fn runs_of_two_sessions_before_stay_in_their_own_dirs() {
        let (store, file1, fs) = session().await;
        let at = RunStoreRef::new(store.clone());
        Recorder::for_call(&at, &RunKey::new("s1/1"), "c1")
            .record(&json!({"agent": "started", "n": 1}))
            .await
            .unwrap();
        for id in ["s2", "s3"] {
            let file = Arc::new(JsonlSessionFile::new(fs.clone(), "/data", id).unwrap());
            file.create(id, Path::new("/p"), 0).await.unwrap();
            store.set_file(file.path(), file.clone());
        }
        for key in ["s1/1/a/b", "s2/4/x"] {
            let key = RunKey::new(key);
            let sink = store.sink(&key);
            sink.append(&started(&key));
            sink.flush().await.unwrap();
        }
        Recorder::for_call(&at, &RunKey::new("s1/1"), "c1")
            .record(&json!({"agent": "handed", "n": 2}))
            .await
            .unwrap();

        let text = store.text().await.unwrap();
        assert!(!text.contains("s1/") && !text.contains("s2/"), "{text}");
        for own in [
            "/data/sessions/s1.d/runs/1%2Fa%2Fb.jsonl",
            "/data/sessions/s2.d/runs/4%2Fx.jsonl",
            "/data/sessions/s1.d/runs/1.jsonl",
        ] {
            assert!(fs.exists(Path::new(own)).await, "{own} is missing");
        }
        let old = SessionRunStore::new(fs.clone(), file1.path().to_path_buf(), file1.clone());
        let order: Vec<_> = (old.tool_records().await.unwrap().into_iter())
            .map(|r| r.state["n"].clone())
            .collect();
        assert_eq!(order, [json!(1), json!(2)]);
    }

    /// A job a subagent started is recorded in the subagent's run: a resume
    /// reads it back with the turn's.
    #[tokio::test]
    async fn the_tool_records_of_a_run_under_a_turn_come_back_too() {
        let (store, _file, _fs) = session().await;
        let at = RunStoreRef::new(store.clone());
        let (turn, child) = (RunKey::new("s1/1"), RunKey::new("s1/1/helper-1"));
        Recorder::for_call(&at, &turn, "c1")
            .record(&json!({"step": "main"}))
            .await
            .unwrap();
        Recorder::for_call(&at, &child, "c2")
            .record(&json!({"step": "helper"}))
            .await
            .unwrap();
        let records = store.tool_records().await.unwrap();
        let steps: Vec<_> = records.iter().map(|r| r.state["step"].clone()).collect();
        assert_eq!(steps, [json!("main"), json!("helper")]);
        assert_eq!(records[1].key, child.effect_key("c2"));
    }
}
