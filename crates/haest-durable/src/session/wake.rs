//! [`DurableSession::wake`]: a wake recorded on the waiting run and read
//! back, with the file as the truth (T91).

use std::io;

use haest_core::run::{RecordError, RunKey, RunStoreRef};

use super::DurableSession;
use crate::Woken;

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

impl DurableSession {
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
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};

    use haest_core::{MemFs, fs::FsRef, session::JsonlSessionFile};

    use super::*;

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
