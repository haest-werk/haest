//! Cutting the conversation back to one of its messages: [`Runtime::rewind`].

use haest_core::{
    now_ms,
    session::{RewindError, SessionRecord, SessionSink, rewind_point},
};

use super::Runtime;

impl<U> Runtime<U> {
    /// Cut the conversation back to message `number` of its session (an
    /// event's number, [`EventSink::emit_numbered`](haest_core::EventSink::emit_numbered)):
    /// every message after it is dropped from the history the model reads
    /// next, and a `rewind` record in the session file drops them from
    /// every resume too. An answer with tool calls keeps the results right
    /// after it ([`rewind_point`]). Messages written from now on take the
    /// next numbers, never a dropped one's.
    ///
    /// Call it between turns. The task list, the spend, the model and the
    /// files the dropped turns changed stay as they are.
    ///
    /// # Errors
    ///
    /// [`RewindError::UnknownMessage`] when the session holds no message of
    /// that number to stop at; [`RewindError::TurnOpen`] when a durable turn
    /// is not over (feature `durable`); [`RewindError::Read`] or
    /// [`RewindError::Write`] when the session file could not be read or the
    /// record did not land. Nothing is cut then.
    pub async fn rewind(&mut self, number: u64) -> Result<(), RewindError> {
        #[cfg(feature = "durable")]
        if (self.durable.as_ref()).is_some_and(crate::durable::Durable::turn_open) {
            return Err(RewindError::TurnOpen);
        }
        let store = self.hooks.store();
        let path = store.path().to_path_buf();
        // A record that did not land is not in the file: the cut is made on
        // what it holds, as a resume would read it.
        let _ = store.flush().await;
        let read = |source| RewindError::Read {
            path: path.clone(),
            source,
        };
        let bytes = self.fs.read(&path).await.map_err(read)?;
        let to = rewind_point(&String::from_utf8_lossy(&bytes), number)?;
        self.hooks
            .append(&SessionRecord::Rewind { t: now_ms(), to });
        store.flush().await.map_err(|source| RewindError::Write {
            path: path.clone(),
            source,
        })?;
        let saved = store.load().await.map_err(read)?;
        self.agent.replace_history(saved.messages);
        Ok(())
    }
}
