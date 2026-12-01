//! The runs that keep a file of their own: a subagent's, under its turn
//! (`<id>/<n>/<name>`), in `<id>.d/runs/`. One writer per file, so every
//! sink of a run writes in one order and a flush covers them all.

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use async_trait::async_trait;
use haest_core::{
    fs::{FsRef, ensure_dir},
    run::RunKey,
    session::{SessionRecord, SessionSink},
};
use tokio::sync::{mpsc, oneshot};

/// The file the run `key` keeps of its own, when it is a run under one of
/// the session's turns (`<id>/<n>/<rest>`, `id` the session file's name):
/// `<dir>/runs/<rest>.jsonl`, `rest` with every byte but `[A-Za-z0-9_-]`
/// written `%XX`, so no key reaches outside the dir and no two share a file.
/// None for any other key: its run is kept in the session file.
pub(super) fn own_file(session: &Path, dir: &Path, key: &RunKey) -> Option<PathBuf> {
    let (rest, under) = of_session(session, key)?;
    under.then(|| run_file(dir, rest))
}

/// The file the run `key` keeps when it is a run of the session at
/// `session`, one a store kept runs for before it moved to another (a
/// fresh session): any key of it (`<id>/<n>`, or under one), in that
/// session's own dir as [`own_file`] names it. Its records never go into
/// the session the store keeps now, and a resume of the old one reads them
/// with its own (its file's writer is not the store's any more).
pub(super) fn left_file(session: &Path, key: &RunKey) -> Option<PathBuf> {
    let (rest, _) = of_session(session, key)?;
    Some(run_file(&session.with_extension("d"), rest))
}

/// What of `key` follows the session's id (`<n>`, or `<n>/<under>`), and
/// whether it is under a turn; None for a key of no turn of that session.
fn of_session<'a>(session: &Path, key: &'a RunKey) -> Option<(&'a str, bool)> {
    let id = session.file_stem()?.to_str()?;
    let rest = key.as_str().strip_prefix(id)?.strip_prefix('/')?;
    let (turn, under) = rest.split_once('/').unwrap_or((rest, ""));
    let turn = !turn.is_empty() && turn.bytes().all(|b| b.is_ascii_digit());
    turn.then_some((rest, !under.is_empty()))
}

fn run_file(dir: &Path, rest: &str) -> PathBuf {
    runs_dir(dir).join(format!("{}.jsonl", escaped(rest)))
}

/// Where the runs with a file of their own are.
pub(super) fn runs_dir(dir: &Path) -> PathBuf {
    dir.join("runs")
}

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Every run file's writer, by path: shared by the store's clones.
#[derive(Clone, Default)]
pub(super) struct RunFiles(Arc<Mutex<HashMap<PathBuf, RunFile>>>);

impl RunFiles {
    /// The writer of `path`, started the first time it is asked for.
    ///
    /// # Panics
    ///
    /// Outside a tokio runtime, the first time: the writer is a task.
    pub(super) fn file(&self, fs: &FsRef, path: &Path) -> RunFile {
        let mut files = self.lock();
        let file = files.entry(path.to_path_buf()).or_insert_with(|| {
            let (tx, rx) = mpsc::unbounded_channel();
            tokio::spawn(write_queue(fs.clone(), path.to_path_buf(), rx));
            RunFile { tx }
        });
        file.clone()
    }

    /// Once every record written to `path` so far has landed; Ok when it
    /// has no writer here.
    pub(super) async fn flush(&self, path: &Path) -> io::Result<()> {
        let file = self.lock().get(path).cloned();
        match file {
            Some(file) => file.flush().await,
            None => Ok(()),
        }
    }

    /// Once every record written to any run file so far has landed.
    pub(super) async fn flush_all(&self) -> io::Result<()> {
        let files: Vec<RunFile> = self.lock().values().cloned().collect();
        let mut first = Ok(());
        for file in files {
            if let Err(e) = file.flush().await
                && first.is_ok()
            {
                first = Err(e);
            }
        }
        first
    }

    /// Held only to look up or add a writer, so a poisoned lock is a bug here.
    fn lock(&self) -> MutexGuard<'_, HashMap<PathBuf, RunFile>> {
        self.0.lock().expect("the run files' lock poisoned")
    }
}

enum Job {
    Line(String),
    /// Where the outcome of the lines since the last flush goes.
    Flush(oneshot::Sender<io::Result<()>>),
}

/// One run file's writer: records land in the order appended.
#[derive(Clone)]
pub(super) struct RunFile {
    tx: mpsc::UnboundedSender<Job>,
}

#[async_trait]
impl SessionSink for RunFile {
    fn append(&self, record: &SessionRecord) {
        let json = serde_json::to_string(record).expect("a session record always serializes");
        let _ = self.tx.send(Job::Line(format!("{json}\n")));
    }

    async fn flush(&self) -> io::Result<()> {
        let stopped = || io::Error::other("the run file's writer has stopped");
        let (done, wait) = oneshot::channel();
        self.tx
            .send(Job::Flush(done))
            .map_err(|_closed| stopped())?;
        wait.await.map_err(|_closed| stopped())?
    }
}

/// Writes `path`'s lines in order: its dir (0700) and the file (0600) made
/// before the first. A line after one that failed starts on a line of its
/// own (a full disk may have kept part of the failed one). A flush says
/// whether a line since the flush before it failed, as the session file's
/// writer does.
async fn write_queue(fs: FsRef, path: PathBuf, mut rx: mpsc::UnboundedReceiver<Job>) {
    let mut made = false;
    let mut torn = false;
    let mut failed: Option<(io::ErrorKind, String)> = None;
    let mut flushed = false;
    while let Some(job) = rx.recv().await {
        match job {
            Job::Line(line) => {
                if std::mem::take(&mut flushed) {
                    failed = None;
                }
                if !made {
                    made = make(&fs, &path).await.is_ok();
                }
                let line = if torn { format!("\n{line}") } else { line };
                let res = fs.append(&path, line.as_bytes()).await;
                torn = res.is_err();
                if let Err(e) = res
                    && failed.is_none()
                {
                    failed = Some((e.kind(), e.to_string()));
                }
            }
            Job::Flush(done) => {
                flushed = true;
                let outcome = match &failed {
                    Some((kind, why)) => Err(io::Error::new(
                        *kind,
                        format!("a run record was not written: {why}"),
                    )),
                    None => Ok(()),
                };
                let _ = done.send(outcome);
            }
        }
    }
}

/// The file's dir (0700) and the file itself (0600), when not there yet.
async fn make(fs: &FsRef, path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        ensure_dir(&**fs, dir).await?;
        fs.chmod(dir, 0o700).await?;
    }
    if !fs.exists(path).await {
        fs.write(path, b"").await?;
        fs.chmod(path, 0o600).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_keeps_a_file_of_its_own_only_under_a_turn_and_never_outside_the_dir() {
        let (session, dir) = (
            Path::new("/d/sessions/s1.jsonl"),
            Path::new("/d/sessions/s1.d"),
        );
        let file = |key: &str| own_file(session, dir, &RunKey::new(key));
        assert_eq!(
            file("s1/3/count-files-1"),
            Some(PathBuf::from(
                "/d/sessions/s1.d/runs/3%2Fcount-files-1.jsonl"
            ))
        );
        assert_eq!(
            file("s1/3/../../x"),
            Some(PathBuf::from(
                "/d/sessions/s1.d/runs/3%2F%2E%2E%2F%2E%2E%2Fx.jsonl"
            ))
        );
        for other in [
            "s1/3", "s1", "s10/3/x", "s1/x/y", "s1//y", "s1/3/", "x/s1/3/y",
        ] {
            assert_eq!(file(other), None, "{other}");
        }
        assert_ne!(
            file("s1/3/a%2Fb"),
            file("s1/3/a/b"),
            "no two keys share a file"
        );
    }
}
