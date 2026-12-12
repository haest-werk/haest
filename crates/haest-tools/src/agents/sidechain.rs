//! T144: where a subagent whose turn ended keeps its history on disk (its
//! sidechain), so a message from main resumes it after a restart or a
//! durable restore too, and a conversation with many ended subagents keeps
//! none of them only in memory.
//!
//! Two files per member in the host's directory: `<name>.json`, its history
//! (a JSON array of [`Message`]), written whole through
//! [`Fs::write_whole`] at the end of each turn, then `<name>.meta.json`,
//! what its next turn is told. The meta is written last and is the commit
//! point: a member with no meta is not restored, and a crash between the
//! two leaves the newer history under the older meta, which a resume reads
//! as it is. A history can hold anything the member read, so the directory
//! is private (0700) and so are the files (0600), as the session's are.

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
pub(super) struct Meta {
    pub depth: u32,
    pub description: String,
    pub subagent_type: Option<String>,
    pub model_spec: String,
    pub last_turn: String,
    pub reopened: u32,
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
    fn history_file(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.json"))
    }

    fn meta_file(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}{META}"))
    }

    /// Write `name`'s history, then its meta.
    ///
    /// # Errors
    ///
    /// An unsafe name, and the file system's own.
    pub(super) async fn save(
        &self,
        name: &str,
        meta: &Meta,
        history: &[Message],
    ) -> io::Result<()> {
        if !safe(name) {
            return Err(io::Error::other(format!("\"{name}\" is not a file name")));
        }
        let fs = self.fs.as_ref();
        ensure_dir(fs, &self.dir).await?;
        fs.chmod(&self.dir, 0o700).await?;
        let history_json = serde_json::to_vec(history).map_err(io::Error::other)?;
        let meta_json = serde_json::to_vec(meta).map_err(io::Error::other)?;
        private_write(fs, &self.history_file(name), &history_json).await?;
        private_write(fs, &self.meta_file(name), &meta_json).await
    }

    /// Every member kept here, by name, that has a readable meta.
    pub(super) async fn list(&self) -> Vec<(String, Meta)> {
        let fs = self.fs.as_ref();
        let Ok(entries) = fs.read_dir(&self.dir).await else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for entry in entries {
            let Some(name) = entry.name.strip_suffix(META).filter(|n| safe(n)) else {
                continue;
            };
            let read = fs.read(&self.meta_file(name)).await;
            if let Some(meta) = read.ok().and_then(|b| serde_json::from_slice(&b).ok()) {
                found.push((name.to_string(), meta));
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    /// `name`'s history.
    ///
    /// # Errors
    ///
    /// An unsafe name, no history, one that does not parse.
    pub(super) async fn load(&self, name: &str) -> io::Result<Vec<Message>> {
        if !safe(name) {
            return Err(io::Error::other(format!("\"{name}\" is not a file name")));
        }
        let bytes = self.fs.read(&self.history_file(name)).await?;
        serde_json::from_slice(&bytes).map_err(io::Error::other)
    }

    /// `name` is not kept here any more (its durable run is its one owner).
    /// Its meta goes first: no meta, no member.
    pub(super) async fn forget(&self, name: &str) {
        if safe(name) {
            let _ = self.fs.remove(&self.meta_file(name)).await;
            let _ = self.fs.remove(&self.history_file(name)).await;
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
