//! The conversation's busy state between its own `status` frames: a
//! compaction the human asked for ([`Hub::set_compacting`]).

use haest_wire::{Outbound, Path, State};

use super::Hub;
use crate::Body;

impl Hub {
    /// The conversation compacts now (`on`: the human's /compact, whose
    /// summary call can take a minute), or no longer does: its last
    /// `status` frame goes out again, numbered as of now, its state
    /// `compacting`, then `idle` once it ends. A peer reads that the
    /// conversation is busy, and a terminal shows it. A compaction runs
    /// between turns, so only an `idle` status becomes `compacting`: during
    /// a turn nothing goes out (saying `running` again would move where the
    /// stream's ring keeps the turn from). Nothing goes out either before
    /// the session published its first status, or when the state would not
    /// change.
    pub fn set_compacting(&self, on: bool) {
        let mut state = self.lock();
        let Some(mut now) = state.status.clone() else {
            return;
        };
        now.state = match (on, now.state) {
            (true, State::Idle) => State::Compacting,
            (false, State::Compacting) => State::Idle,
            _ => return,
        };
        now.last_seq = state.framer.seq();
        state.push(Path::main(), Body::Wire(Outbound::Status(now)), None);
    }

    /// The state the conversation's last `status` frame said; idle before
    /// the first.
    pub(crate) fn last_state(&self) -> State {
        self.lock()
            .status
            .as_ref()
            .map(|s| s.state)
            .unwrap_or_default()
    }
}
