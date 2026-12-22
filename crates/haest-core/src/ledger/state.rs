//! A ledger's sums behind its lock ([`State`]), what they read against
//! the caps in force, and a meter's spend as the human reads it
//! ([`spent`]).

use super::{LedgerSnapshot, hold::Holds, temporary::TemporaryCaps};
use crate::{
    caps::{ConversationCap, ConversationCapOverrides, ConversationCaps},
    messages::dollars,
    plural::counted,
    remedy::{Limit, Remedies},
    threshold::{Action, Crossing, LedgerSite, Meter, Reading, Scope, Watch},
};

/// The conversation's USD.
const USD: Meter = Meter::Usd(Scope::Conversation);
/// The conversation's unpriced tokens.
const TOKENS: Meter = Meter::Tokens(Scope::Conversation);

/// A ledger's sums, behind its lock.
pub(super) struct State {
    pub(super) usd: f64,
    pub(super) usd_estimated: bool,
    pub(super) unpriced_tokens: u64,
    pub(super) set: ConversationCapOverrides,
    /// In force over `set` until their moment; never in a snapshot.
    pub(super) temporary: Option<TemporaryCaps>,
    pub(super) warnings: Watch<LedgerSite>,
    pub(super) defaults: ConversationCaps,
    pub(super) remedies: Remedies,
    /// USD held for spenders running now ([`Ledger::reserve`](super::Ledger::reserve)).
    pub(super) holds: Holds,
}

impl State {
    /// An empty ledger's, with `defaults` as its caps.
    pub(super) fn new(defaults: ConversationCaps) -> Self {
        Self {
            usd: 0.0,
            usd_estimated: false,
            unpriced_tokens: 0,
            set: ConversationCapOverrides::default(),
            temporary: None,
            warnings: Watch::default(),
            defaults,
            remedies: Remedies::default(),
            holds: Holds::default(),
        }
    }

    /// The caps in force: each one the temporary one, else the one the human
    /// set, else the default. Temporary ones past their moment are gone
    /// already: [`Ledger::state`](super::Ledger::state) ends them.
    pub(super) fn caps(&self) -> ConversationCaps {
        let temporary = self.temporary.map(|t| t.caps).unwrap_or_default();
        ConversationCaps {
            max_usd: (temporary.max_usd)
                .or(self.set.max_usd)
                .unwrap_or(self.defaults.max_usd),
            max_unpriced_tokens: (temporary.max_unpriced_tokens)
                .or(self.set.max_unpriced_tokens)
                .unwrap_or(self.defaults.max_unpriced_tokens),
        }
    }

    /// A lasting cap, in place of the temporary one for the same cap.
    pub(super) fn set_cap(&mut self, cap: ConversationCap) {
        let mut meanwhile = self.temporary.map(|t| t.caps).unwrap_or_default();
        match cap {
            ConversationCap::Usd(v) => {
                self.set.max_usd = Some(v);
                meanwhile.max_usd = None;
            }
            ConversationCap::UnpricedTokens(v) => {
                self.set.max_unpriced_tokens = Some(v);
                meanwhile.max_unpriced_tokens = None;
            }
        }
        self.temporary =
            (self.temporary)
                .filter(|_| !meanwhile.is_empty())
                .map(|t| TemporaryCaps {
                    caps: meanwhile,
                    ..t
                });
    }

    pub(super) fn snapshot(&self) -> LedgerSnapshot {
        LedgerSnapshot {
            usd: self.usd,
            unpriced_tokens: self.unpriced_tokens,
            caps: (!self.set.is_empty()).then_some(self.set),
            usd_estimated: self.usd_estimated,
        }
    }

    /// The conversation's USD (marked when some of it is an estimate) and
    /// unpriced tokens against the caps in force.
    pub(super) fn readings(&self) -> [Reading; 2] {
        let caps = self.caps();
        let reading = |meter, value: f64, cap: f64, limit| {
            Reading::new(meter, value)
                .with_cap(cap)
                .with_limit(Limit::Conversation(limit))
        };
        [
            reading(
                USD,
                self.usd,
                caps.max_usd,
                ConversationCap::Usd(caps.max_usd),
            )
            .with_estimated(self.usd_estimated),
            reading(
                TOKENS,
                self.unpriced_tokens as f64,
                caps.max_unpriced_tokens as f64,
                ConversationCap::UnpricedTokens(caps.max_unpriced_tokens),
            ),
        ]
    }

    /// What is spent counts as heard: a warning already past its mark stays
    /// quiet, one under it re-arms.
    pub(super) fn rearm(&mut self) {
        self.settle(self.readings());
    }

    /// Takes `readings` as heard.
    pub(super) fn settle(&mut self, readings: [Reading; 2]) {
        self.warnings
            .settle(|m| readings.into_iter().find(|r| r.meter == m));
    }

    /// The warnings a charge crossed. Their text (the threshold's and the
    /// host's remedy) is written once the ledger is unlocked.
    pub(super) fn due_warnings(&mut self) -> Vec<Crossing> {
        let readings = self.readings();
        self.warnings.check(
            |m| readings.into_iter().find(|r| r.meter == m),
            Action::Warn,
        )
    }
}

/// What a conversation meter stands at against its cap: "$8.00 spent of
/// $10" (`≈$8.00` when some of it is an estimate), "900 unpriced tokens
/// billed (no cap)".
pub(crate) fn spent(r: &Reading) -> String {
    let (used, cap) = match r.meter {
        Meter::Usd(_) => (
            format!("{} spent", dollars(r.value, r.estimated)),
            r.cap.map(|cap| format!("${cap}")),
        ),
        _ => (
            format!("{} billed", counted(r.value as u64, "unpriced token")),
            r.cap.map(|cap| (cap as u64).to_string()),
        ),
    };
    match cap {
        Some(cap) => format!("{used} of {cap}"),
        None => format!("{used} (no cap)"),
    }
}
