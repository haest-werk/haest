//! What ends a turn's wait before its time: an event sent to it
//! ([`Durable::wake`]) or the human's input ([`Durable::ends_the_wait`]),
//! each recorded in the session file before the turn goes on.

use std::io;

use haest_core::{Agent, EventSink, StopReason, TurnOutcome, error::report, run::RecordError};
use haest_durable::{MAX_PAYLOAD_BYTES, Waiting, Woken};
use haest_tools::JobHub;
use serde_json::Value;

use super::Durable;
use crate::{WakeError, hooks::begin_turn, main_input::MainInput};

/// A failed [`DurableSession::wake`](haest_durable::DurableSession::wake)
/// in this crate's words.
fn wake_failed(error: haest_durable::WakeError) -> WakeError {
    use haest_durable::WakeError as Durable;
    match error {
        Durable::AlreadyWoken => WakeError::Woken,
        Durable::NotWaiting => WakeError::NotWaiting,
        Durable::OtherEvent { event, waits_for } => WakeError::OtherEvent { event, waits_for },
        Durable::Read(error) => WakeError::Read(error),
        Durable::Write(error) => WakeError::Record(error),
        Durable::NotShown => WakeError::Record(RecordError::Write(io::Error::other(
            "the wait's end is not in the session file after its write",
        ))),
        Durable::Unknown => WakeError::Unknown,
        // Fail closed: an outcome this haest does not know is not
        // taken as known, so its sender is not told to resend blind.
        _ => WakeError::Unknown,
    }
}

impl Durable {
    /// `event` was sent with `payload`: the turn that waits for it goes on
    /// (recorded first, so a restart before it does keeps it). A payload
    /// over [`MAX_PAYLOAD_BYTES`] of JSON is refused.
    pub(crate) async fn wake(&mut self, event: &str, payload: Value) -> Result<(), WakeError> {
        let bytes = payload.to_string().len();
        if bytes > MAX_PAYLOAD_BYTES {
            let max = MAX_PAYLOAD_BYTES;
            return Err(WakeError::TooBig { bytes, max });
        }
        let woken = Woken::Event {
            event: event.to_string(),
            payload,
        };
        self.session.wake(woken).await.map_err(wake_failed)
    }

    /// `waiting`'s wait ended early by `input` (non-empty): its end
    /// recorded, `input` steered in, and the turn goes on with it as the
    /// next thing the model reads. A turn that ends before it reads it, for
    /// any reason (the human's stop, a failure, a cap), leaves it queued:
    /// it is taken off again and comes back unread. A wake already in the
    /// file ends the wait the same way. When the file shows nothing waits
    /// any more, `input` runs as a turn of its own.
    ///
    /// An end that cannot be recorded (the file cannot be read first,
    /// refuses the write, or does not show it read back) ends nothing:
    /// gone on, the turn would read only the records that landed, answer
    /// its Wait call "waiting" again and never read the input. The turn
    /// still waits, armed, and ends `Error`, saying why and what it waits
    /// for, with `input` unread.
    pub(super) async fn ends_the_wait(
        &mut self,
        agent: &mut Agent,
        input: &MainInput,
        waiting: &Waiting,
        jobs: Option<&JobHub>,
        sink: &mut dyn EventSink,
    ) -> TurnOutcome {
        let control = agent.control();
        match self.session.wake(Woken::Message).await.map_err(wake_failed) {
            Ok(()) | Err(WakeError::Woken) => {}
            Err(WakeError::NotWaiting) => {
                self.disarm();
                return self.new_turn(agent, &input.text(), jobs, sink).await;
            }
            Err(error) => {
                // One string for the human here and the turn's end, which is
                // all a peer sees of it.
                let why = match &error {
                    WakeError::Unknown => {
                        "The input did not run: the wait's end may or may not be \
                         recorded, and the session file cannot be read to tell, so the turn \
                         still waits."
                            .to_string()
                    }
                    WakeError::Read(_) => format!(
                        "The input did not run: the session file cannot be read, so the wait's \
                         end was not written and the turn still waits: {}",
                        report(&error)
                    ),
                    _ => format!(
                        "The input did not run: the wait's end could not be written to the \
                         session file, so the turn still waits: {}",
                        report(&error)
                    ),
                };
                self.hooks.error(&why);
                self.says_it_waits();
                let mut end = TurnOutcome::error(StopReason::Error, why);
                end.input_unread = true;
                return end;
            }
        }
        self.session.take_waiting();
        self.disarm();
        let steered = input.steer(&control);
        begin_turn(jobs, Some(&waiting.run));
        let run = agent.resume_durable(&waiting.run, sink).await;
        let mut end = self.ended(&waiting.run, run, &control, true).await;
        // A turn takes what is queued at its next step, all of it as one
        // message: still queued, none of it was read.
        if steered.withdraw(&control) {
            end.input_unread = true;
        }
        end
    }
}
