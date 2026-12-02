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
    /// to the conversation, its stream or its ledger.
    ///
    /// The call is given up when the session ends first. Cancel-safe:
    /// dropped before it resolves, the model call is dropped with it.
    ///
    /// # Errors
    ///
    /// [`SessionError::Closed`] once the session ended, or when it ends
    /// before the answer; [`SessionError::Unsupported`] when the conversation
    /// handed it no view; [`SessionError::SideQuestion`] when the model gave
    /// no answer.
    pub async fn side_question(
        &self,
        question: &str,
        earlier: &[SideExchange],
    ) -> Result<SideAnswer, SessionError> {
        if self.tx.is_closed() || self.hub.is_closed() {
            return Err(SessionError::Closed);
        }
        let Some(view) = &self.view else {
            return Err(SessionError::Unsupported {
                what: "answer side questions",
            });
        };
        let cancel = CancellationToken::new();
        tokio::select! {
            biased;
            answered = view.side_question(question, earlier, &cancel) => {
                answered.map_err(SessionError::SideQuestion)
            }
            // The session ended: the model call is dropped here.
            () = self.tx.closed() => Err(SessionError::Closed),
        }
    }
}
