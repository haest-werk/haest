//! The model's history file (the `history_file` setting, after Freehand,
//! arXiv 2612.02442): main's history, written before each of its model
//! calls ([`RuntimeHooks::write_history`]); an edit the model made of it
//! taken before the next ([`RuntimeHooks::adopt_edit`]); and what main's
//! system prompt says of it and of the meter ([`prompt_note`]).

use std::{
    collections::BTreeMap,
    hash::{DefaultHasher, Hasher},
    path::{Path, PathBuf},
    sync::Mutex,
};

use haest_core::{
    __private::check_pairs, Agent, Message, error::report, fs::FsRef, now_ms,
    session::SessionRecord,
};
use serde_json::Value;

use super::{RuntimeHooks, held};
use crate::world::private_spill_dir;

/// The file's name in the conversation's spill dir.
const FILE_NAME: &str = "history.json";

/// The model's history file: where it is, and what haest knows of it.
pub(super) struct HistoryFile {
    /// `<spill dir>/history.json`: inside the data dir, private, the same
    /// for the runtime's life (a /clear keeps it), and mounted read-write
    /// in a sandbox on the disk, so the model's shell reaches it there too.
    path: PathBuf,
    /// The world's files, the session file's own.
    fs: FsRef,
    /// Held only while this file's own code runs, never across a write.
    state: Mutex<FileState>,
}

/// What haest last wrote to the file: its bytes' hash, and how many of the
/// history's first messages they hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Written {
    hash: u64,
    len: usize,
}

#[derive(Default)]
struct FileState {
    /// None until the first write: a file an earlier run left is not
    /// taken as an edit.
    written: Option<Written>,
    /// What the model is told of its edits, at the next step that ran tools.
    notes: Vec<String>,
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
        }
    }

    /// `bytes` as the file's whole content, its dir made (private) first
    /// when it is not there.
    async fn write(&self, bytes: &[u8]) -> Result<(), String> {
        if let Some(dir) = self.path.parent()
            && !self.fs.exists(dir).await
        {
            private_spill_dir(self.fs.as_ref(), dir)
                .await
                .map_err(|e| report(&e))?;
        }
        (self.fs.write_whole(&self.path, bytes).await).map_err(|e| report(&e))
    }
}

impl FileState {
    /// The file read as `bytes`, against main's `history` now: the new
    /// history when it holds an edit that can be taken. An edit taken or
    /// refused leaves a note for the model, and its bytes are remembered,
    /// so the same bytes are never noted twice.
    fn adopt(&mut self, bytes: &[u8], history: &[Message]) -> Option<Vec<Message>> {
        let written = self.written?;
        let hash = hash_of(bytes);
        if hash == written.hash {
            return None;
        }
        match edited(bytes, written, history) {
            Ok((next, len)) => {
                let before = written.len;
                self.notes.push(format!(
                    "[haest] loaded your edited history file ({before} -> {len} messages)"
                ));
                self.written = Some(Written { hash, len });
                Some(next)
            }
            Err(why) => {
                self.notes.push(format!(
                    "[haest] your edited history file was not loaded: {why}. The history is as it was."
                ));
                self.written = Some(Written { hash, ..written });
                None
            }
        }
    }
}

/// The history the edit `bytes` makes, and how many messages the file held:
/// the file's messages, then the ones added to `history` since haest wrote
/// it (the step's answer and its tool results). Why not, when it is not
/// `{"messages": [...]}`, the history was replaced since (a /clear, a
/// rewind, a compaction), or a provider would refuse it.
fn edited(
    bytes: &[u8],
    written: Written,
    history: &[Message],
) -> Result<(Vec<Message>, usize), String> {
    let mut file: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("it is not JSON ({e})"))?;
    let messages = (file.get_mut("messages").map(Value::take))
        .ok_or_else(|| "it has no \"messages\" list".to_string())?;
    let mut next: Vec<Message> = serde_json::from_value(messages)
        .map_err(|e| format!("its messages are not haest's ({e})"))?;
    let len = next.len();
    let unchanged = |head: &[Message]| hash_of(&file_bytes(head)) == written.hash;
    let tail = (history.get(written.len..))
        .filter(|_| unchanged(&history[..written.len]))
        .ok_or_else(|| "the conversation changed since the file was written".to_string())?;
    next.extend_from_slice(tail);
    let next = check_pairs(next).map_err(|e| e.to_string())?;
    Ok((next, len))
}

/// The file's bytes for `history`: `{"messages": [...]}`, pretty, so a
/// line-oriented tool reads and edits it, each message in the session
/// file's form.
fn file_bytes(history: &[Message]) -> Vec<u8> {
    let file = BTreeMap::from([("messages", history)]);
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

/// What main's system prompt says of the history file at `history` and of
/// the meter; None with neither on.
fn prompt_note(history: Option<&Path>, meter: bool) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(path) = history {
        parts.push(format!(
            "Your conversation history is kept in the file {}, as JSON: {{\"messages\": [...]}}, one entry per message. haest rewrites it before every model call. You may edit it to remove, shorten or reorganize anything in it: if the file changed, your version is what the next model call sends, and the messages added since haest wrote it (your latest answer and its tool results) are kept after yours. Keep it valid JSON in the same shape. An edit that does not parse, or that leaves a tool call without its result or a result without its call, is not loaded, and you are told why.",
            path.display()
        ));
    }
    if meter {
        parts.push("After each step that ran tools, a line follows with the step number, the context size, the tokens and cost so far, and the time elapsed.".into());
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

impl RuntimeHooks {
    /// Where main's history file is; None with `history_file` off.
    pub(crate) fn history_path(&self) -> Option<&Path> {
        self.0.history.as_ref().map(|f| f.path.as_path())
    }

    /// What main's system prompt says of the history file and the meter;
    /// None with neither on.
    pub(crate) fn loop_note(&self) -> Option<String> {
        prompt_note(self.history_path(), self.0.meter.is_some())
    }

    /// The notes for the model about its edits, taken.
    pub(super) fn take_history_notes(&self) -> Vec<String> {
        (self.0.history.as_ref())
            .map(|f| std::mem::take(&mut held(&f.state).notes))
            .unwrap_or_default()
    }

    /// The model's edit of its history file, when it made one that can be
    /// taken: main's history becomes the file's messages and the ones added
    /// since it was written, and the session file records it
    /// ([`SessionRecord::History`]). Whether it was taken.
    pub(super) async fn adopt_edit(&self, agent: &mut Agent) -> bool {
        let Some(file) = &self.0.history else {
            return false;
        };
        // Gone or unreadable: nothing to take, and the next write puts it back.
        let Ok(bytes) = file.fs.read(&file.path).await else {
            return false;
        };
        let Some(history) = held(&file.state).adopt(&bytes, agent.history()) else {
            return false;
        };
        self.append(&SessionRecord::History {
            t: now_ms(),
            messages: history.clone(),
        });
        agent.replace_history(history);
        true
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
                    let (hash, len) = (hash_of(&bytes), history.len());
                    state.written = Some(Written { hash, len });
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
