//! What comes for a [`Runtime`]'s turns that the human did not start:
//! EXPERIMENTAL durable turns (feature `durable`), the one a resumed session
//! goes on with, what a turn that waits waits for and its event, and the
//! next arrival a session's driver waits on.

use super::Runtime;

impl<U> Runtime<U> {
    /// EXPERIMENTAL (feature `durable`): the durable turn a resumed session
    /// goes on with before any other, because it stopped part way (a kill,
    /// a crash, an error, a session closed while it ran; the human's
    /// interrupt ends it); None when there is none, or the
    /// `durable` setting is off. [`next_agent_turn`](Self::next_agent_turn)
    /// hands it out first, as an empty input [`run`](Self::run) goes on with.
    #[cfg(feature = "durable")]
    #[cfg_attr(docsrs, doc(cfg(feature = "durable")))]
    pub fn unfinished_turn(&self) -> Option<&haest_core::run::RunKey> {
        self.durable.as_ref()?.unfinished()
    }

    /// EXPERIMENTAL (feature `durable`): what the conversation's last turn
    /// waits for (haest-durable's Wait tool), when it waits; None when it
    /// does not, or the `durable` setting is off. Once its time comes (the
    /// waker rings), its event is sent ([`wake`](Self::wake)) or a message
    /// comes in, it goes on: [`next_agent_turn`](Self::next_agent_turn)
    /// hands it out as an empty input, and a turn of the human's ends the
    /// wait early and goes on with their text.
    #[cfg(feature = "durable")]
    #[cfg_attr(docsrs, doc(cfg(feature = "durable")))]
    pub fn waiting(&self) -> Option<&haest_durable::Waiting> {
        self.durable.as_ref()?.waiting()
    }

    /// EXPERIMENTAL (feature `durable`): `event` was sent to the
    /// conversation with `payload` (JSON; `null` for nothing). The turn that
    /// waits for it goes on: the event is recorded in the session file first,
    /// so a restart before it does keeps it, and
    /// [`next_agent_turn`](Self::next_agent_turn) hands the turn out.
    ///
    /// # Errors
    ///
    /// [`WakeError`](crate::WakeError): nothing waits, it waits for another
    /// event, something woke it already, the payload is over
    /// [`MAX_PAYLOAD_BYTES`](haest_durable::MAX_PAYLOAD_BYTES) of JSON (the
    /// model reads it whole), the `durable` setting is off, or the session
    /// file failed. The event was not taken, and can be sent again, in
    /// every case but [`WakeError::Unknown`](crate::WakeError::Unknown): a
    /// write reported failure and the file cannot be read to tell whether
    /// it landed.
    #[cfg(feature = "durable")]
    #[cfg_attr(docsrs, doc(cfg(feature = "durable")))]
    pub async fn wake(
        &mut self,
        event: &str,
        payload: serde_json::Value,
    ) -> Result<(), crate::WakeError> {
        match self.durable.as_mut() {
            Some(durable) => durable.wake(event, payload).await,
            None => Err(crate::WakeError::Off),
        }
    }

    /// EXPERIMENTAL (feature `durable`): resolves when the time of the turn
    /// that waits comes (the waker rings): [`next_agent_turn`](Self::next_agent_turn)
    /// then hands it out. Never while nothing waits for a time. Cancel-safe.
    /// A host driven by haest-session needs none of this: the session hears
    /// the alarm itself.
    #[cfg(feature = "durable")]
    #[cfg_attr(docsrs, doc(cfg(feature = "durable")))]
    pub async fn alarm(&mut self) {
        match self.durable.as_mut() {
            Some(durable) => durable.alarm().await,
            None => std::future::pending().await,
        }
    }

    /// Whether the last turn this process ran was a durable turn it
    /// suspended (feature `durable`): it stays the conversation's last turn,
    /// so no turn of main's own starts on top of it, until the human's next.
    pub(crate) fn turn_suspended(&self) -> bool {
        #[cfg(feature = "durable")]
        if let Some(durable) = &self.durable {
            return durable.suspended();
        }
        false
    }

    /// Whether the conversation's last turn is not over: a resume goes on
    /// with it (`Durable::turn_open`).
    #[cfg(all(test, feature = "durable"))]
    pub(crate) fn turn_open(&self) -> bool {
        (self.durable.as_ref()).is_some_and(crate::durable::Durable::turn_open)
    }

    /// The next time something comes for a turn the human did not start: an
    /// arrival in the inbox, or (feature `durable`) the alarm of a turn that
    /// waits. Cancel-safe; never, once nothing can come, nor while a
    /// suspended turn is the last one ([`Self::turn_suspended`]: what
    /// arrives waits for the human's next turn).
    #[cfg(feature = "session")]
    pub(crate) async fn next_arrival(&mut self) {
        #[cfg(feature = "durable")]
        if let Some(durable) = self.durable.as_mut() {
            if durable.suspended() {
                return std::future::pending().await;
            }
            tokio::select! {
                more = self.inbox.wait() => if !more {
                    durable.alarm().await;
                },
                () = durable.alarm() => {}
            }
            return;
        }
        if !self.inbox.wait().await {
            std::future::pending::<()>().await;
        }
    }
}
