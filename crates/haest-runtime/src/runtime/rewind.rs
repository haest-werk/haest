//! Cutting the conversation back to one of its messages: [`Runtime::rewind`].

use haest_core::{
    now_ms,
    session::{Cut, RewindError, SessionSink},
};

use super::Runtime;

impl<U> Runtime<U> {
    /// Cut the conversation back to message `number` of `session` (an
    /// event's number, [`EventSink::emit_numbered`](haest_core::EventSink::emit_numbered),
    /// in the session it was written to): every message after it is
    /// dropped from the history the model reads next, and a `rewind` record
    /// in the session file drops them from every resume too. An answer with
    /// tool calls keeps the results right after it
    /// ([`rewind_point`](haest_core::session::rewind_point)): the number of
    /// the last message kept comes back. Messages written from now on take
    /// the next numbers, never a dropped one's.
    ///
    /// Call it between turns. The task list, the spend, the model and the
    /// files the dropped turns changed stay as they are, and so does work
    /// they started that outlives a turn: a background subagent, a job, a
    /// program still running, a durable tool's saved state. A result one of
    /// them brings later arrives in the cut conversation.
    ///
    /// What the conversation holds is made from what the file held plus the
    /// record, so the two agree. When the write reports an error, the file
    /// is read again: an error that was another record's leaves the cut
    /// made; a rewind record that did not land is undone in memory too.
    ///
    /// Two things the file cannot settle. When the write reports an error
    /// and the file cannot be read back either, the rewind is reported not
    /// made and memory is left whole, though the record may have landed: a
    /// resume then finds the cut. And because memory is rebuilt from the
    /// file, a message below the cut whose own record never landed (a full
    /// disk) is gone from memory after the rewind too, though the model read
    /// it before; when it was an answer with tool calls, the results of
    /// those calls that did land stay, with no call before them.
    ///
    /// # Errors
    ///
    /// [`RewindError::OtherSession`] when `session` is not the one the
    /// conversation is on (a /clear numbers its new one from 1 again);
    /// [`RewindError::UnknownMessage`] when the session holds no message of
    /// that number to stop at (a message whose record did not land among
    /// them); [`RewindError::TurnOpen`] when a durable turn is not over
    /// (feature `durable`); [`RewindError::Read`] or [`RewindError::Write`]
    /// when the session file could not be read or the record did not land
    /// (or the file could not be read back to tell, above). Nothing is cut
    /// then.
    pub async fn rewind(&mut self, session: &str, number: u64) -> Result<u64, RewindError> {
        #[cfg(feature = "durable")]
        if (self.durable.as_ref()).is_some_and(crate::durable::Durable::turn_open) {
            return Err(RewindError::TurnOpen);
        }
        let store = self.hooks.store();
        if session != store.session_id() {
            return Err(RewindError::OtherSession {
                asked: session.to_string(),
                current: store.session_id().to_string(),
            });
        }
        let path = store.path().to_path_buf();
        // A record that did not land is not in the file: the cut is made on
        // what it holds, as a resume would read it.
        let _ = store.flush().await;
        let read = self.fs.read(&path).await;
        let before = read.map_err(|source| RewindError::Read {
            path: path.clone(),
            source,
        })?;
        let cut = Cut::of(&before, number, now_ms())?;
        store.append(&cut.record);
        // In force from the moment the record is queued, as in the file.
        let history = self.agent.history().to_vec();
        self.agent.replace_history(cut.session.messages.clone());
        self.hooks.history_replaced();
        let numbers = (self.hooks).replace_numbers(cut.session.numbers.clone());
        if let Err(source) = store.flush().await {
            let after = self.fs.read(&path).await;
            if !after.is_ok_and(|after| cut.landed_in(&after)) {
                self.agent.replace_history(history);
                self.hooks.replace_numbers(numbers);
                return Err(RewindError::Write { path, source });
            }
        }
        Ok(cut.to)
    }
}
