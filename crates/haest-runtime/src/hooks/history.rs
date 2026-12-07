//! The model's history file (the `history_file` setting, after Freehand,
//! arXiv 2612.02442): main's history, written before each of its model
//! calls ([`RuntimeHooks::write_history`]); an edit the model made of it
//! taken before the next ([`RuntimeHooks::adopt_edit`], judged in
//! judge.rs), and given back when the API rejects it (rejected.rs); and what
//! main's system prompt says of it ([`prompt_note`]). Its media are
//! placeholders, as in the session file's `history` record
//! ([`placeheld`]): base64 is no use to the model in a file it edits, and
//! is written once, in the message that brought it.
//!
//! haest reads and writes the file outside any sandbox, in a dir the
//! model's shell may write. It reads a plain file only
//! ([`Fs::read_plain`](haest_core::fs::Fs::read_plain): no link followed,
//! no file another name links to, no more than [`MAX_EDIT`]), and writes a
//! new file under a name nothing has and renames it over the path, so
//! nothing the shell put there is read or written through.

mod judge;
mod rejected;

use std::{
    borrow::Cow,
    collections::BTreeMap,
    hash::{DefaultHasher, Hasher},
    io,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use haest_core::{
    __private::{counted, placeheld},
    Agent, Message,
    error::report,
    fs::FsRef,
    now_ms,
    session::SessionRecord,
};

use self::{judge::Taken, rejected::Pending};
use super::{RuntimeHooks, held};
use crate::world::private_spill_dir;

/// The file's name in the conversation's spill dir.
const FILE_NAME: &str = "history.json";

/// The most of an edit read; a bigger one is refused. A file haest wrote
/// bigger than this is read up to its own size.
const MAX_EDIT: usize = 8 << 20;

/// The model's history file: where it is, and what haest knows of it.
pub(super) struct HistoryFile {
    /// `<spill dir>/history.json`: inside the data dir, private, the same
    /// for the runtime's life (a /clear keeps it), and mounted read-write
    /// in a sandbox on the disk, so the model's shell reaches it there too.
    path: PathBuf,
    /// The world's files, the session file's own.
    fs: FsRef,
    /// Held only while this file's own code runs, never across a read or a
    /// write.
    state: Mutex<FileState>,
    /// Set at the first write, which sweeps what earlier ones left.
    swept: AtomicBool,
}

/// What haest last wrote to the file: its bytes' hash and size, and how
/// many of the history's first messages they hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Written {
    hash: u64,
    len: usize,
    size: usize,
}

#[derive(Default)]
struct FileState {
    /// None until the first write, and again once the host replaced the
    /// history (a /clear, a rewind): a file from before is no edit.
    written: Option<Written>,
    /// What was judged since the last write, so the same is never judged
    /// twice: the hash of the bytes read, or of why they could not be.
    seen: Option<u64>,
    /// What the model is told of its edits, at its next step note.
    lines: Vec<String>,
    /// An edit taken, until a model call with it is answered.
    pending: Option<Pending>,
    /// A write failed and the human was told: told again once one works.
    failing: bool,
}

impl HistoryFile {
    /// The history file in `spill_dir`, read and written through `fs`.
    pub(super) fn new(spill_dir: &Path, fs: FsRef) -> Self {
        Self {
            path: spill_dir.join(FILE_NAME),
            fs,
            state: Mutex::default(),
            swept: AtomicBool::new(false),
        }
    }

    /// `bytes` as the file's whole content: put in a new file beside it,
    /// under a name nothing has, then renamed over it, so a link the model
    /// put in its place is replaced, never written through. Its dir is made
    /// (private) first when it is not there.
    async fn write(&self, bytes: &[u8]) -> Result<(), String> {
        let dir = self.path.parent().unwrap_or(Path::new("/"));
        if !self.fs.exists(dir).await {
            private_spill_dir(self.fs.as_ref(), dir)
                .await
                .map_err(|e| report(&e))?;
        }
        let new_ones = format!(".{FILE_NAME}.");
        if !self.swept.swap(true, Ordering::Relaxed) {
            self.sweep(dir, &new_ones).await;
        }
        let new = dir.join(format!("{new_ones}{}", uuid::Uuid::new_v4().simple()));
        let wrote = match self.fs.write(&new, bytes).await {
            Ok(()) => self.fs.rename(&new, &self.path).await,
            Err(e) => Err(e),
        };
        if wrote.is_err() {
            let _ = self.fs.remove(&new).await;
        }
        wrote.map_err(|e| report(&e))
    }

    /// The new files named `new_ones…` in `dir` removed: a process killed
    /// between a write and its rename left them, and every one there before
    /// this process's first write is such a one. Best effort.
    async fn sweep(&self, dir: &Path, new_ones: &str) {
        let Ok(entries) = self.fs.read_dir(dir).await else {
            return;
        };
        for entry in entries.iter().filter(|e| e.name.starts_with(new_ones)) {
            let _ = self.fs.remove(&dir.join(&entry.name)).await;
        }
    }

    /// The file's bytes, at most `cap`; None when it is not there (the
    /// next write puts it back). A link, a file another name links to, or
    /// one over `cap` is refused, saying why.
    async fn read(&self, cap: usize) -> Option<Result<Vec<u8>, String>> {
        match self.fs.read_plain(&self.path, cap.saturating_add(1)).await {
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => Some(Err(report(&e))),
            Ok(bytes) if bytes.len() > cap => Some(Err(format!("it is over {cap} bytes"))),
            Ok(bytes) => Some(Ok(bytes)),
        }
    }
}

/// The file's bytes for `history`: `{"messages": [...]}`, pretty, so a
/// line-oriented tool reads and edits it, each message in the session
/// file's form, its media as placeholders.
fn file_bytes(history: &[Message]) -> Vec<u8> {
    let messages: Vec<Cow<'_, Message>> = history.iter().map(placeheld).collect();
    let file = BTreeMap::from([("messages", messages)]);
    let mut bytes = serde_json::to_vec_pretty(&file).expect("a message always serializes");
    bytes.push(b'\n');
    bytes
}

/// Compared only within this process, never written down.
fn hash_of(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    hasher.finish()
}

/// What main's system prompt says of the history file at `path`.
pub(super) fn prompt_note(path: &Path) -> String {
    format!(
        "Your conversation history is kept in the file {}, as JSON: {{\"messages\": [...]}}, one entry per message. haest rewrites it before every model call. You may edit it to remove, shorten or reorganize anything in it: if the file changed, your version is what the next model call sends, and the messages added since haest wrote it (your latest answer and its tool results) are kept after yours. Keep it valid JSON in the same shape. An image or a document in it shows as a placeholder that haest fills back in: keep the placeholder to keep it, remove its part to drop it. An edit that does not parse, or that leaves a tool call without its result or a result without its call, is not loaded, and you are told why.",
        path.display()
    )
}

impl RuntimeHooks {
    /// Where main's history file is; None with `history_file` off.
    pub(crate) fn history_path(&self) -> Option<&Path> {
        self.0.history.as_ref().map(|f| f.path.as_path())
    }

    /// The lines for main's model about its edits, taken.
    pub(super) fn take_history_lines(&self) -> Vec<String> {
        (self.0.history.as_ref())
            .map(|f| std::mem::take(&mut held(&f.state).lines))
            .unwrap_or_default()
    }

    /// The host replaced main's history (a /clear, a rewind): the file
    /// holds the history that is gone, so it is no edit of the new one,
    /// and nothing said of it or waiting on it still stands.
    pub(crate) fn history_replaced(&self) {
        if let Some(file) = &self.0.history {
            let mut state = held(&file.state);
            *state = FileState {
                failing: state.failing,
                ..FileState::default()
            };
        }
    }

    /// The model's edit of its history file, when it made one that can be
    /// taken: main's history becomes the file's messages and the ones added
    /// since it was written, the session file records it
    /// ([`SessionRecord::History`]), and the history before it is kept
    /// until a call with it is answered. The model and the human are told
    /// of an edit taken or refused. Whether one was taken.
    pub(super) async fn adopt_edit(&self, agent: &mut Agent) -> bool {
        let Some(file) = &self.0.history else {
            return false;
        };
        let Some(written) = held(&file.state).written else {
            return false;
        };
        let Some(read) = file.read(written.size.max(MAX_EDIT)).await else {
            return false;
        };
        let read = read.as_deref().map_err(String::as_str);
        let judged = held(&file.state).judge(read, agent.history());
        let taken = match judged {
            None => return false,
            Some(Err(why)) => {
                held(&file.state).lines.push(format!(
                    "[haest] your edited history file was not loaded: {why}. The history is as it was."
                ));
                self.info(&format!(
                    "The model's edit of its history file was not loaded: {why}."
                ));
                return false;
            }
            Some(Ok(taken)) => taken,
        };
        let Taken { history, from, to } = taken;
        let to = counted(to, "message");
        {
            let mut state = held(&file.state);
            state.taken(agent.history(), &history);
            state.lines.push(format!(
                "[haest] loaded your edited history file ({from} -> {to})"
            ));
        }
        self.info(&format!(
            "The model edited its history file: {from} -> {to}."
        ));
        self.record_history(&history);
        agent.replace_history(history);
        true
    }

    /// `history` in the session file in place of main's history before
    /// ([`SessionRecord::History`]), its media as placeholders: their bytes
    /// are in the file already, in the messages that brought them, and
    /// replay puts them back.
    fn record_history(&self, history: &[Message]) {
        let messages = history.iter().map(|m| placeheld(m).into_owned()).collect();
        self.append(&SessionRecord::History {
            t: now_ms(),
            messages,
        });
    }

    /// Main's history into the file, whole or not at all. A write that
    /// fails is told to the human once, until one works: the file keeps
    /// the copy before, and an edit of it is still read against that copy.
    pub(super) async fn write_history(&self, agent: &Agent) {
        let Some(file) = &self.0.history else {
            return;
        };
        let history = agent.history();
        let bytes = file_bytes(history);
        let wrote = file.write(&bytes).await;
        let why = {
            let mut state = held(&file.state);
            match wrote {
                Ok(()) => {
                    state.written = Some(Written {
                        hash: hash_of(&bytes),
                        len: history.len(),
                        size: bytes.len(),
                    });
                    state.seen = None;
                    state.failing = false;
                    return;
                }
                Err(_) if state.failing => return,
                Err(why) => {
                    state.failing = true;
                    why
                }
            }
        };
        self.warn(&format!(
            "Could not write the history file {}: {why}. The model sees the last copy written.",
            file.path.display()
        ));
    }
}

#[cfg(test)]
mod tests;
