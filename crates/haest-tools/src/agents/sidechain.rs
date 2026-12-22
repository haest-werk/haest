//! T144: where a subagent whose turn ended keeps its history on disk (its
//! sidechain), so a message from main resumes it after a restart or a
//! durable restore too, and a conversation with many ended subagents keeps
//! none of them only in memory.
//!
//! Two kinds of file per member in the host's directory:
//! `<name>.<n>.json`, its history (a JSON array of [`Message`]) as of its
//! `n`th turn's end (`n` is the number of times it was resumed, so each turn
//! writes a new generation), and `<name>.meta.json`, what its next turn is
//! told (camelCase keys). Writing the meta is the one commit: the history of
//! generation `n` goes first, then the meta naming `n`, then every other
//! generation is deleted. A crash before the meta leaves the old meta with
//! its own, intact history (the new one is deleted by the next write); a
//! member with no meta is not restored. A member resumed as often as it may
//! be keeps its meta alone, so a restart still says why it cannot go on. A
//! history can hold anything the member read, so the directory is private
//! (0700) and so are the files (0600), as the session's are.

use std::{
    fmt, io,
    path::{Path, PathBuf},
};

use haest_core::{
    Message,
    fs::{Fs, FsRef, ensure_dir},
};
use serde::{Deserialize, Serialize};

/// Where ended subagents' histories are kept: a directory on an [`Fs`], the
/// host's own, per conversation
/// ([`SubagentParent::sidechains`](crate::SubagentParent::sidechains)).
///
/// # Examples
///
/// A place beside a session's file, on an in-memory file system.
///
/// ```
/// use haest_core::fs::MemFs;
/// use haest_tools::Sidechains;
///
/// let side = Sidechains::new(MemFs::new(), "/data/sessions/s1.d/agents");
/// assert!(format!("{side:?}").contains("s1.d/agents"));
/// ```
#[derive(Clone)]
pub struct Sidechains {
    fs: FsRef,
    dir: PathBuf,
}

impl fmt::Debug for Sidechains {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sidechains")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl Sidechains {
    /// Sidechains in `dir` on `fs`; the directory is made on the first write.
    pub fn new(fs: impl Into<FsRef>, dir: impl Into<PathBuf>) -> Self {
        Self {
            fs: fs.into(),
            dir: dir.into(),
        }
    }
}

/// What a resumed member's next turn needs besides its history.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Meta {
    pub depth: u32,
    pub description: String,
    pub subagent_type: Option<String>,
    /// Its system prompt leaves out the instruction files (T157); a meta
    /// written before it says nothing, which is false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub omit_context: bool,
    /// Where it worked, when not in the conversation's directory (T198).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    pub model_spec: String,
    pub last_turn: String,
    /// How many times it was resumed: also the generation of its history.
    pub reopened: u32,
}

/// What a directory holds of ended members.
#[derive(Default)]
pub(super) struct Listing {
    /// Each member with a readable meta, by name.
    pub found: Vec<(String, Meta)>,
    /// What could not be read, one line each, for the log.
    pub problems: Vec<String>,
}

const META: &str = ".meta.json";

/// A member name a file may carry: the slug's own bytes. Anything else is
/// not kept on disk (it would reach outside the directory).
fn safe(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Sidechains {
    fn history_file(&self, name: &str, generation: u32) -> PathBuf {
        self.dir.join(format!("{name}.{generation}.json"))
    }

    fn meta_file(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}{META}"))
    }

    /// Write `name`'s history (None: a member that may not be resumed again
    /// keeps its meta alone) as generation `meta.reopened`, then the meta,
    /// then drop the other generations.
    ///
    /// # Errors
    ///
    /// An unsafe name, and the file system's own.
    pub(super) async fn save(
        &self,
        name: &str,
        meta: &Meta,
        history: Option<&[Message]>,
    ) -> io::Result<()> {
        if !safe(name) {
            return Err(io::Error::other(format!("\"{name}\" is not a file name")));
        }
        let fs = self.fs.as_ref();
        ensure_dir(fs, &self.dir).await?;
        fs.chmod(&self.dir, 0o700).await?;
        if let Some(history) = history {
            let json = serde_json::to_vec(history).map_err(io::Error::other)?;
            private_write(fs, &self.history_file(name, meta.reopened), &json).await?;
        }
        let json = serde_json::to_vec(meta).map_err(io::Error::other)?;
        private_write(fs, &self.meta_file(name), &json).await?;
        self.prune(name, history.map(|_| meta.reopened)).await;
        Ok(())
    }

    /// Every member kept here, by name, that has a readable meta.
    pub(super) async fn list(&self) -> Listing {
        let fs = self.fs.as_ref();
        let mut listing = Listing::default();
        let entries = match fs.read_dir(&self.dir).await {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return listing,
            Err(e) => {
                let dir = self.dir.display();
                listing
                    .problems
                    .push(format!("{dir} could not be listed: {e}"));
                return listing;
            }
        };
        for entry in entries {
            let Some(name) = entry.name.strip_suffix(META).filter(|n| safe(n)) else {
                continue;
            };
            let file = self.meta_file(name);
            let read = fs.read(&file).await.map_err(io::Error::other);
            let meta = read.and_then(|b| serde_json::from_slice(&b).map_err(io::Error::other));
            match meta {
                Ok(meta) => listing.found.push((name.to_string(), meta)),
                Err(e) => {
                    let file = file.display();
                    listing.problems.push(format!("{file} was skipped: {e}"));
                }
            }
        }
        listing.found.sort_by(|a, b| a.0.cmp(&b.0));
        listing
    }

    /// `name`'s history of generation `generation`.
    ///
    /// # Errors
    ///
    /// An unsafe name, no history, one that does not parse.
    pub(super) async fn load(&self, name: &str, generation: u32) -> io::Result<Vec<Message>> {
        if !safe(name) {
            return Err(io::Error::other(format!("\"{name}\" is not a file name")));
        }
        let bytes = self.fs.read(&self.history_file(name, generation)).await?;
        serde_json::from_slice(&bytes).map_err(io::Error::other)
    }

    /// `name` is not kept here any more (its durable run is its one owner).
    /// Its meta goes first: no meta, no member.
    pub(super) async fn forget(&self, name: &str) {
        if safe(name) {
            let _ = self.fs.remove(&self.meta_file(name)).await;
            self.prune(name, None).await;
        }
    }

    /// Delete `name`'s histories but generation `keep`, if any.
    async fn prune(&self, name: &str, keep: Option<u32>) {
        let Ok(entries) = self.fs.read_dir(&self.dir).await else {
            return;
        };
        let prefix = format!("{name}.");
        for entry in entries {
            let generation = (entry.name.strip_prefix(&prefix))
                .and_then(|rest| rest.strip_suffix(".json"))
                .and_then(|n| n.parse::<u32>().ok());
            if generation.is_some_and(|g| Some(g) != keep) {
                let _ = self.fs.remove(&self.dir.join(&entry.name)).await;
            }
        }
    }
}

/// `data` at `path`, whole, for its owner alone.
async fn private_write(fs: &dyn Fs, path: &Path, data: &[u8]) -> io::Result<()> {
    if !fs.exists(path).await {
        fs.write(path, b"").await?;
        fs.chmod(path, 0o600).await?;
    }
    fs.write_whole(path, data).await?;
    fs.chmod(path, 0o600).await
}
