//! The repeat check: the same tool, the same input, the same result, a
//! model learning nothing (an A,B,A,B cycle counts too). One count per
//! distinct call, nudged at half the cap and stopped at it; no threshold.

use super::{Gauge, TurnGuard, signature::signature};
use crate::{
    caps::TurnCaps, messages::ToolCall, plural::counted, remedy::Limit, threshold::NUDGE_SHARE,
    tool::ToolOutput,
};

/// One distinct call+result, and how often it came.
pub(super) struct Repeat {
    pub(super) key: u64,
    pub(super) name: String,
    pub(super) count: u64,
}

impl TurnGuard {
    /// `call` answered `out`: one more of its kind.
    pub(super) fn count_repeat(&mut self, call: &ToolCall, out: &ToolOutput) {
        let key = signature(call, out);
        match self.repeats.iter_mut().find(|r| r.key == key) {
            Some(r) => r.count = r.count.saturating_add(1),
            None => self.repeats.push(Repeat {
                key,
                name: call.name.clone(),
                count: 1,
            }),
        }
    }

    pub(super) fn repeat_gauges(&self, cap: u32) -> Vec<Gauge> {
        self.repeats
            .iter()
            .map(|Repeat { name, count, .. }| Gauge {
                used: *count as f64,
                cap: f64::from(cap),
                stop: format!(
                    "{name} was called {} with identical input and returned the identical result each time -- haest was stuck in a loop (the cap is {}).",
                    counted(*count, "time"),
                    counted(cap, "repeat"),
                ),
                limit: Limit::Repeats(cap),
            })
            .collect()
    }

    /// Each repeat at half its cap (at least two calls), once per turn. Two
    /// identical calls in one step reach a cap of one before the stop does,
    /// so the cap may be one; the count never is.
    pub(super) fn repeat_nudges(&mut self, caps: Option<&TurnCaps>) -> Vec<String> {
        let Some(cap) = caps.map(|c| c.max_repeats).filter(|cap| *cap > 0) else {
            return Vec::new();
        };
        let nudge_at = (f64::from(cap) * NUDGE_SHARE).ceil().max(2.0);
        let due = self
            .repeats
            .iter()
            .filter(|r| r.count as f64 >= nudge_at && !self.nudged.contains(&r.key));
        let due: Vec<(u64, String)> = due
            .map(|Repeat { key, name, count }| (*key, format!("You have called {name} with identical input {count} times this turn and got the identical result every time -- you look stuck in a loop, and calling it again will not change the answer. At {} the turn is stopped.", counted(cap, "repeat"))))
            .collect();
        self.nudged.extend(due.iter().map(|(key, _)| *key));
        due.into_iter().map(|(_, text)| text).collect()
    }
}
