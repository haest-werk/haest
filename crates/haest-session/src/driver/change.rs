//! A change between turns ([`Control`]): made on the conversation, and
//! what every peer hears of it besides the status that follows.

use haest_core::error::BoxError;
use haest_wire::{Outbound, Path};

use super::Driver;
use crate::{Control, Driven, SessionError};

impl<D: Driven> Driver<D> {
    /// A change between turns; nothing changes when it fails.
    pub(super) async fn change(&mut self, control: Control) -> Result<(), SessionError> {
        let failed = |what| move |source: BoxError| SessionError::Control { what, source };
        match control {
            Control::Interrupt => Ok(()),
            Control::SetModelSpec(spec) => self
                .driven
                .set_model_spec(&spec)
                .map_err(failed("set the model")),
            Control::SetEffort(effort) => {
                self.driven.set_effort(effort);
                Ok(())
            }
            Control::Clear => self.driven.clear().await.map_err(failed("clear")),
            Control::Rewind { session, to } => {
                let kept =
                    (self.driven.rewind(&session, to).await).map_err(SessionError::Rewind)?;
                // In the stream where it was made, so a peer that shows the
                // conversation drops what it cut, and one that catches up
                // reads it in order.
                let rewound = Outbound::Rewound { session, to: kept };
                self.hub.publish(Path::main(), rewound);
                Ok(())
            }
            Control::SetCompactPercent(percent) => (self.driven)
                .set_compact_percent(percent)
                .map_err(failed("set where it compacts")),
            Control::SetIdleCompact(on) => (self.driven)
                .set_idle_compact(on)
                .map_err(failed("set idle compaction")),
            Control::Wake { event, payload } => {
                (self.driven.wake(&event, payload).await).map_err(failed("wake"))
            }
            // The handle serves these through the aside, never the driver.
            Control::StopAgent(_) | Control::MessageAgent { .. } | Control::StopJob(_) => Err(
                failed("reach the background work")("the session serves it at once".into()),
            ),
        }
    }
}
