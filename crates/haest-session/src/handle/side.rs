//! [`SessionHandle::side_question`]: answered off the driver, from the
//! conversation's published view, so it never waits for a turn.

use haest_core::side_question::{SideAnswer, SideExchange};
use tokio_util::sync::CancellationToken;

use super::SessionHandle;
use crate::{Driven, SessionError};

impl<D: Driven> SessionHandle<D> {
    /// Ask the conversation's model `question` beside the conversation
    /// ([`Backend::side_question`](crate::Backend::side_question)): its
    /// messages as they stand now, the last model call's included while a
    /// turn runs, then `earlier`'s exchanges, then the question; its model
    /// and effort, no tools. Answered from the view the conversation handed
    /// the session when it started ([`Driven::view`]), on the caller's task:
    /// it never waits for the running turn, never stops it, and adds nothing
    /// to the conversation's history or its stream.
    ///
    /// What the call cost goes on the conversation's ledger (haest-core
    /// does that), and the stream's status says so: between turns a status
    /// frame with the new `usd` is published before this returns; while a
    /// turn runs, the status at its end carries it, as it carries the
    /// turn's own spend.
    ///
    /// The call is given up as soon as the session begins to end (a close,
    /// every handle gone, a panic on the driver), before the conversation's
    /// own close saves it, so nothing it spends lands after that save.
    /// Cancel-safe: dropped before it resolves, the model call is dropped
    /// with it.
    ///
    /// # Errors
    ///
    /// [`SessionError::Closed`] once the session began to end, or when it
    /// does before the answer; [`SessionError::Unsupported`] when the
    /// conversation handed it no view; [`SessionError::SideQuestion`] when
    /// the model gave no answer.
    pub async fn side_question(
        &self,
        question: &str,
        earlier: &[SideExchange],
    ) -> Result<SideAnswer, SessionError> {
        if self.ending.is_cancelled() {
            return Err(SessionError::Closed);
        }
        let Some(view) = &self.view else {
            return Err(SessionError::Unsupported {
                what: "answer side questions",
            });
        };
        let cancel = CancellationToken::new();
        let answered = tokio::select! {
            biased;
            answered = view.side_question(question, earlier, &cancel) => {
                answered.map_err(SessionError::SideQuestion)
            }
            // The session is ending: the model call is dropped here.
            () = self.ending.cancelled() => return Err(SessionError::Closed),
        };
        // The spend nothing published yet goes out now (between turns; a
        // running turn's end publishes it), before the answer does. A
        // session that ended meanwhile has no stream to tell.
        let _ = self.snapshot().await;
        answered
    }
}
