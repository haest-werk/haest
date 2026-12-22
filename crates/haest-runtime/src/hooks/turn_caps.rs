//! The human's own caps on each turn (`/budget turn 5`), over the settings':
//! to last for this run, or for a while. Never in the session file.

use std::time::Duration;

use haest_core::{caps::TurnCaps, now_ms};

use haest_tools::HumanUsd;

use super::{RuntimeHooks, held};

/// Turn caps the human changed: None = as it was, 0 = no cap.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct TurnCapOverrides {
    pub(crate) usd: Option<f64>,
    pub(crate) tokens: Option<u64>,
    pub(crate) steps: Option<u32>,
    pub(crate) time: Option<Duration>,
    /// One subagent's spend, for those started from now on.
    pub(crate) agent_usd: Option<f64>,
    /// Turns in a row no human started, before the inbox's gate holds.
    pub(crate) agent_turns: Option<u32>,
}

impl TurnCapOverrides {
    fn apply(self, caps: &mut TurnCaps) {
        caps.max_turn_usd = self.usd.unwrap_or(caps.max_turn_usd);
        caps.max_turn_tokens = self.tokens.unwrap_or(caps.max_turn_tokens);
        caps.max_turn_steps = self.steps.unwrap_or(caps.max_turn_steps);
        caps.max_turn_time = self.time.unwrap_or(caps.max_turn_time);
    }

    /// These, and `under`'s where these name none.
    fn or(self, under: Self) -> Self {
        Self {
            usd: self.usd.or(under.usd),
            tokens: self.tokens.or(under.tokens),
            steps: self.steps.or(under.steps),
            time: self.time.or(under.time),
            agent_usd: self.agent_usd.or(under.agent_usd),
            agent_turns: self.agent_turns.or(under.agent_turns),
        }
    }

    /// These but the ones `named` names.
    fn without(self, named: Self) -> Self {
        Self {
            usd: self.usd.filter(|_| named.usd.is_none()),
            tokens: self.tokens.filter(|_| named.tokens.is_none()),
            steps: self.steps.filter(|_| named.steps.is_none()),
            time: self.time.filter(|_| named.time.is_none()),
            agent_usd: self.agent_usd.filter(|_| named.agent_usd.is_none()),
            agent_turns: (self.agent_turns).filter(|_| named.agent_turns.is_none()),
        }
    }
}

/// What the human set: to last, and until a moment (ms since the epoch).
#[derive(Default)]
pub(super) struct HumanTurnCaps {
    set: TurnCapOverrides,
    temporary: Option<(TurnCapOverrides, u64)>,
    /// When the temporary ones were set: a clock behind it was set back.
    since_ms: u64,
}

impl HumanTurnCaps {
    /// The caps in force at `now_ms`, each the temporary one, else the
    /// lasting one; temporary ones whose moment has come, or set after `now_ms`, are ended first.
    fn in_force(&mut self, now_ms: u64) -> TurnCapOverrides {
        self.temporary
            .take_if(|(_, until)| *until <= now_ms || now_ms < self.since_ms);
        let meanwhile = self.temporary.map(|(caps, _)| caps);
        meanwhile.unwrap_or_default().or(self.set)
    }
}

impl RuntimeHooks {
    /// To last for this run, in place of a temporary one for the same cap.
    pub(crate) fn set_turn_caps(&self, caps: TurnCapOverrides) {
        let mut human = held(&self.0.turn_caps);
        human.set = caps.or(human.set);
        human.temporary = (human.temporary)
            .map(|(meanwhile, until)| (meanwhile.without(caps), until))
            .filter(|(left, _)| *left != TurnCapOverrides::default());
    }

    /// Until `until_ms`, in place of the temporary ones before; none named
    /// ends those now.
    pub(crate) fn set_temporary_turn_caps(&self, caps: TurnCapOverrides, until_ms: u64) {
        let mut human = held(&self.0.turn_caps);
        human.since_ms = now_ms();
        human.temporary = (caps != TurnCapOverrides::default()).then_some((caps, until_ms));
    }

    /// The temporary ones in force, and when they end.
    pub(crate) fn temporary_turn_caps(&self) -> Option<(TurnCapOverrides, u64)> {
        let mut human = held(&self.0.turn_caps);
        human.in_force(now_ms());
        human.temporary
    }

    /// The human's caps in force: a temporary one over a lasting one.
    pub(crate) fn human_caps(&self) -> TurnCapOverrides {
        held(&self.0.turn_caps).in_force(now_ms())
    }

    /// The human's cap on one subagent's spend, and whether it ends.
    pub(crate) fn human_agent_usd(&self) -> Option<HumanUsd> {
        let mut human = held(&self.0.turn_caps);
        let usd = human.in_force(now_ms()).agent_usd?;
        let temporary = (human.temporary).is_some_and(|(caps, _)| caps.agent_usd.is_some());
        Some(HumanUsd { usd, temporary })
    }

    /// The human's caps over the settings' `caps`.
    pub(super) fn apply_human_caps(&self, caps: &mut TurnCaps) {
        self.human_caps().apply(caps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both read under the one lock the caller holds, so no reader sees a
    /// temporary cap beside a lasting one set after it.
    #[test]
    fn a_temporary_cap_is_over_the_lasting_one_until_its_moment() {
        let usd = |usd| TurnCapOverrides {
            usd: Some(usd),
            ..Default::default()
        };
        let mut human = HumanTurnCaps {
            set: usd(1.0),
            temporary: Some((usd(5.0), 100)),
            since_ms: 50,
        };
        assert_eq!(human.in_force(99), usd(5.0));
        assert_eq!(human.in_force(100), usd(1.0));
        assert!(human.temporary.is_none());
        human.temporary = Some((usd(5.0), 100));
        assert_eq!(human.in_force(50), usd(5.0));
        assert_eq!(human.in_force(49), usd(1.0), "the clock was set back");
    }
}
