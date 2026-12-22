//! Caps for a while ([`Ledger::set_temporary_caps`]): in force until a
//! moment, then gone, with no timer. Whatever locks the ledger next ends
//! them first ([`State::end_temporary_caps`]).

use super::{Ledger, state::State};
use crate::{caps::ConversationCapOverrides, now_ms};

/// Caps that end by themselves, as [`Ledger::temporary_caps`] reports them.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct TemporaryCaps {
    /// The caps they replace meanwhile; a None field = that cap is as it was.
    pub caps: ConversationCapOverrides,
    /// When they end, in milliseconds since the Unix epoch.
    pub until_ms: u64,
    /// When they were set: a clock behind it was set back.
    pub(super) set_ms: u64,
}

impl Ledger {
    /// Caps from the human for a while: in force over the lasting ones
    /// ([`set_cap`](Self::set_cap)) until the wall clock
    /// ([`now_ms`](crate::now_ms)) reaches `until_ms`, or is set back to before this call, then gone. A None
    /// field leaves its cap as it was; 0 = no cap meanwhile. They replace the
    /// temporary caps set before, and an empty override ends those now.
    ///
    /// Never in a [`snapshot`](Self::snapshot), so nothing is persisted and a
    /// conversation resumed from its log has its lasting caps. A lasting cap
    /// set meanwhile replaces the temporary one for that cap;
    /// [`restore`](Self::restore) ends them all. Once they end, the warning
    /// is heard again at the next charge past its mark, and what was spent
    /// meanwhile counts against the lasting caps.
    ///
    /// # Examples
    ///
    /// ```
    /// use haest_core::{
    ///     Usage,
    ///     caps::{ConversationCapOverrides, ConversationCaps},
    ///     ledger::{Ledger, NoLedgerHooks},
    ///     now_ms,
    /// };
    ///
    /// let caps = ConversationCaps { max_usd: 10.0, max_unpriced_tokens: 0 };
    /// let ledger = Ledger::new(caps, NoLedgerHooks);
    /// ledger.charge(&Usage::default().with_cost_usd(12.0));
    /// assert!(ledger.exhausted().is_some());
    ///
    /// // $20 for the next hour.
    /// let lift = ConversationCapOverrides { max_usd: Some(20.0), ..Default::default() };
    /// ledger.set_temporary_caps(lift, now_ms() + 3_600_000);
    /// assert!(ledger.exhausted().is_none());
    ///
    /// // Ended early: $10 again.
    /// ledger.set_temporary_caps(ConversationCapOverrides::default(), 0);
    /// assert!(ledger.exhausted().is_some());
    /// ```
    pub fn set_temporary_caps(&self, caps: ConversationCapOverrides, until_ms: u64) {
        let mut state = self.state();
        if caps.is_empty() {
            // Every moment has come by then.
            state.end_temporary_caps(u64::MAX);
        } else {
            state.temporary = Some(TemporaryCaps {
                caps,
                until_ms,
                set_ms: now_ms(),
            });
            state.rearm();
        }
    }

    /// The temporary caps in force and when they end, or None.
    /// [`caps`](Self::caps) already counts them in.
    pub fn temporary_caps(&self) -> Option<TemporaryCaps> {
        self.state().temporary
    }
}

impl State {
    /// End the temporary caps whose moment has come by `now_ms`, or all of
    /// them when the clock was set back to before they were set. The caps
    /// back in force are news: a warning at a share of one re-arms even if
    /// the spend is past it, while one at a fixed amount stays heard.
    pub(super) fn end_temporary_caps(&mut self, now_ms: u64) {
        if (self.temporary)
            .take_if(|t| t.until_ms <= now_ms || now_ms < t.set_ms)
            .is_some()
        {
            // No cap, no share of it to be past.
            let uncapped = self.readings().map(|r| r.with_cap(0.0));
            self.settle(uncapped);
        }
    }
}
