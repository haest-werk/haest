//! [`DurableSession::wake`]: a wake recorded on the waiting run and read
//! back, with the file as the truth.

use std::io;

use haest_core::run::{RecordError, RunKey, RunStoreRef};

use super::DurableSession;
use crate::{MAX_PAYLOAD_BYTES, Woken};

/// Attempts at reading a wake back after recording it, before memory
/// takes a write that reported success as the truth. The retry covers a
/// read that fails once and then succeeds; a disk that keeps failing
/// fails every attempt, so they are not spaced out.
const READ_BACK_ATTEMPTS: usize = 3;

/// Why [`DurableSession::wake`] took nothing, or cannot tell whether it
/// did. Each state has its own variant, and a disk failure says whether
/// anything was written.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WakeError {
    /// The wait is already woken: a second wake would never be read.
    #[error("the wait is already woken")]
    Woken,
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
    /// The event's payload is over [`MAX_PAYLOAD_BYTES`] of JSON: the
    /// model reads it whole.
    #[error("the payload is {bytes} bytes of JSON, over the {max} a wait takes")]
    TooBig {
        /// The payload's size, as JSON.
        bytes: usize,
        /// The most a wait takes.
        max: usize,
    },
    /// The session file could not be read before anything was written:
    /// nothing was recorded, and the same wake can be sent again once
    /// the file reads.
    #[error("the session file cannot be read")]
    Read(#[source] io::Error),
    /// The record could not be written, and the file shows it did not
    /// land.
    #[error(transparent)]
    Write(RecordError),
    /// The write reported success, but the file read back does not show
    /// the wait ended: the record was lost.
    #[error("the wait's end is not in the session file after its write")]
    NotShown,
    /// The write reported failure and the file cannot be read to tell
    /// whether it landed: whether the wake was taken is unknown. Sending
    /// it again is safe: while the file cannot be read nothing is
    /// written ([`WakeError::Read`]), and once it reads, a wake that
    /// landed is answered [`WakeError::Woken`].
    #[error("the wake may or may not be recorded: the session file cannot be read")]
    Unknown,
}

/// A wake read back from the file: shown as woken or not, or
/// unreadable after every attempt.
enum ReadBack {
    Shown(bool),
    Unreadable,
}

impl DurableSession {
    /// Record `woken` on the waiting run and read it back as woken.
    ///
    /// The file is the truth. Before writing, memory is brought up to date
    /// with it: a wake already in the file is answered
    /// [`WakeError::Woken`] and never joined by a second, and a
    /// waiting run only the file holds (memory lost it to a failed read) is
    /// found. After writing, the record counts once the file shows it,
    /// whatever its write reported. When the file cannot be read back after
    /// a write that reported success, memory takes the write as the truth,
    /// so the turn does not keep waiting on a wake the file holds.
    ///
    /// # Errors
    ///
    /// [`WakeError::NotWaiting`], [`WakeError::Woken`] and
    /// [`WakeError::OtherEvent`] for the states, [`WakeError::TooBig`] for
    /// an event's payload, and [`WakeError::Read`] when the file cannot be
    /// read first: nothing is written in any of these. After the write,
    /// [`WakeError::Write`] or [`WakeError::NotShown`] when the file does
    /// not show the record, and [`WakeError::Unknown`] when a write that
    /// reported failure cannot be checked.
    pub async fn wake(&mut self, woken: Woken) -> Result<(), WakeError> {
        let run = self.waiting.as_ref().map(|w| (w.run.clone(), w.woken));
        match run {
            // Taken already, whether or not the file reads now.
            Some((_, true)) => return Err(WakeError::Woken),
            Some((run, false)) => _ = self.waits(&run).await.map_err(WakeError::Read)?,
            None => self.reload_waiting().await.map_err(WakeError::Read)?,
        }
        let waiting = self.waiting.clone().ok_or(WakeError::NotWaiting)?;
        if waiting.woken {
            return Err(WakeError::Woken);
        }
        if let Woken::Event { event, payload } = &woken {
            if !waiting.waits_for(event) {
                return Err(WakeError::OtherEvent {
                    event: event.clone(),
                    waits_for: waiting.event.clone(),
                });
            }
            let bytes = payload.to_string().len();
            if bytes > MAX_PAYLOAD_BYTES {
                let max = MAX_PAYLOAD_BYTES;
                return Err(WakeError::TooBig { bytes, max });
            }
        }
        let store = RunStoreRef::new(self.store.clone());
        let wrote = waiting.wake(&store, woken).await;
        match (wrote, self.read_back(&waiting.run).await) {
            (_, ReadBack::Shown(true)) => Ok(()),
            (Ok(()), ReadBack::Shown(false)) => Err(WakeError::NotShown),
            (Ok(()), ReadBack::Unreadable) => {
                if let Some(waiting) = &mut self.waiting {
                    waiting.woken = true;
                }
                Ok(())
            }
            (Err(e), ReadBack::Shown(false)) => Err(WakeError::Write(e)),
            (Err(_), ReadBack::Unreadable) => Err(WakeError::Unknown),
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
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};

    use haest_core::{
        MemFs, Message,
        fs::FsRef,
        session::{JsonlSessionFile, SessionRecord, SessionSink},
    };

    use super::*;

    /// A session over a fresh file `s1`, and the file.
    async fn session() -> (DurableSession, Arc<JsonlSessionFile>) {
        let fs = FsRef::new(MemFs::new());
        let file = Arc::new(JsonlSessionFile::new(fs.clone(), "/data", "s1").unwrap());
        file.create("s1", Path::new("/p"), 0).await.unwrap();
        let durable = DurableSession::open(fs, file.path(), file.clone(), "s1")
            .await
            .unwrap();
        (durable, file)
    }

    /// RS-PUB-6: the wake future runs across await points on spawned
    /// tasks, so it must stay `Send` (compile-only; the future is
    /// dropped unpolled).
    #[tokio::test]
    async fn the_wake_future_is_send() {
        fn assert_send<F: Send>(_: F) {}
        async fn wake_once(session: &mut DurableSession, woken: Woken) -> Result<(), WakeError> {
            session.wake(woken).await
        }
        let (mut durable, _file) = session().await;
        assert_send(wake_once(&mut durable, Woken::Message));
    }

    /// A turn that stopped part way in this process (an error) leaves an
    /// open run that does not wait. A wake then finds nothing waiting, and
    /// changes nothing: the stopped turn is not made unfinished, which would
    /// put it in front of the human's next turn.
    #[tokio::test]
    async fn a_wake_with_nothing_waiting_leaves_a_stopped_turn_alone() {
        let (mut durable, file) = session().await;
        let key = durable.next_key();
        file.append(&SessionRecord::Run {
            t: 1,
            key: key.clone(),
            input_hash: "0f".into(),
            base: 0,
        });
        file.append(&SessionRecord::Message {
            t: 2,
            n: None,
            message: Message::user("a turn that errored"),
        });
        file.flush().await.unwrap();

        let woke = durable.wake(Woken::Message).await;
        assert!(matches!(woke, Err(WakeError::NotWaiting)), "{woke:?}");
        assert!(durable.unfinished().is_none(), "nothing to go on with");
        assert_eq!(durable.next_key().as_str(), "s1/2", "the numbering holds");
    }

    /// A session whose file holds a turn that waits for the event "go".
    async fn waiting_on_go() -> (DurableSession, FsRef, std::path::PathBuf) {
        let fs = FsRef::new(MemFs::new());
        let file = Arc::new(JsonlSessionFile::new(fs.clone(), "/data", "s1").unwrap());
        file.create("s1", Path::new("/p"), 0).await.unwrap();
        let key = RunKey::new("s1/1").effect_key("c1");
        let log = [
            r#"{"type":"run","t":1,"key":"s1/1","inputHash":"0f","base":0}"#.to_string(),
            r#"{"type":"message","t":2,"message":{"role":"assistant","content":[{"type":"tool_call","id":"c1","name":"Wait","input":{"event":"go"}}],"provider":"p","model":"m","usage":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"reasoning":0},"stopReason":"tool_use"}}"#.to_string(),
            format!(r#"{{"type":"tool_state","t":3,"key":"{key}","callId":"c1","state":{{"wait":"waiting","event":"go","reason":"the go"}}}}"#),
        ];
        let path = file.path().to_path_buf();
        fs.append(&path, format!("{}\n", log.join("\n")).as_bytes())
            .await
            .unwrap();
        let durable = DurableSession::open(fs.clone(), &path, file.clone(), "s1")
            .await
            .unwrap();
        assert!(durable.waiting().is_some_and(|w| !w.woken), "it waits");
        (durable, fs, path)
    }

    /// An event's payload over [`MAX_PAYLOAD_BYTES`] of JSON is refused
    /// before anything is written, after the state checks (a wrong event
    /// says so first), and the wait stays intact: one exactly at the cap
    /// wakes it.
    #[tokio::test]
    async fn an_event_payload_over_the_cap_is_refused_and_writes_nothing() {
        let (mut durable, fs, path) = waiting_on_go().await;
        // A JSON string is its characters and two quotes.
        let sized = |bytes: usize| serde_json::Value::String("x".repeat(bytes - 2));
        let event = |event: &str, bytes: usize| Woken::Event {
            event: event.into(),
            payload: sized(bytes),
        };
        let over = MAX_PAYLOAD_BYTES + 1;

        let wrong = durable.wake(event("stop", over)).await;
        assert!(
            matches!(wrong, Err(WakeError::OtherEvent { .. })),
            "{wrong:?}"
        );
        let woke = durable.wake(event("go", over)).await;
        assert!(matches!(woke, Err(WakeError::TooBig { .. })), "{woke:?}");
        let file = String::from_utf8(fs.read(&path).await.unwrap()).unwrap();
        assert!(!file.contains(r#""wait":"event""#), "{file}");
        assert!(
            durable.waiting().is_some_and(|w| !w.woken),
            "it still waits"
        );

        durable.wake(event("go", MAX_PAYLOAD_BYTES)).await.unwrap();
        assert!(durable.waiting().is_some_and(|w| w.woken), "it woke");
    }
}
