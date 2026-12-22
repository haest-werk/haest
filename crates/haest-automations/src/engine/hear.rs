//! From an event to a run that may start: the conditions, then the limits.

use serde_json::{Map, Value};

use super::{
    Armed, Notice, Out, What, ms,
    state::{Event, Settling},
};
use crate::{ConditionError, JobStatus, rule::Then};

/// How often in a row a condition may fail before its rule is paused.
const MAX_ERRORS: u32 = 3;

/// The most events that wait for a run to end.
const MAX_WAITING: usize = 100;

const HOUR: u64 = 60 * 60 * 1000;

impl Armed {
    /// Hear `event`, and note what came of it.
    pub(super) fn hear(
        &mut self,
        now: u64,
        host: &Map<String, Value>,
        event: Event,
        out: &mut Out,
    ) {
        let last = Value::from(event.data.clone());
        let source = event.source;
        let refused = match self.judge(now, host, &event, out) {
            Ok(()) => self.admit(now, event),
            Err(what) => Some(what),
        };
        if let Some(what) = refused {
            self.note(now, out, what);
        }
        self.state.sources[source].last = Some(last);
    }

    /// Whether the rule may fire for `event`: not paused, not its own doing,
    /// and every condition holds.
    pub(super) fn judge(
        &mut self,
        now: u64,
        host: &Map<String, Value>,
        event: &Event,
        out: &mut Out,
    ) -> Result<(), What> {
        if self.state.paused {
            return Err(What::Paused);
        }
        let before = event.chain.iter().filter(|r| **r == self.rule.name);
        if before.count() >= self.rule.max_chain as usize {
            return Err(What::Cycle);
        }
        match self.unmet(now, host, event) {
            Ok(unmet) => {
                self.dirty |= std::mem::take(&mut self.state.errors) > 0;
                unmet.map_or(Ok(()), |condition| Err(What::NoMatch { condition }))
            }
            Err(error) => {
                let error = error.to_string();
                self.state.errors += 1;
                self.dirty = true;
                if self.state.errors >= MAX_ERRORS {
                    self.pause(out);
                    let error = error.clone();
                    out.tell(&self.rule.name, Notice::PausedOnErrors { error });
                }
                Err(What::ConditionFailed { error })
            }
        }
    }

    /// The first condition that does not hold, counted from 1.
    pub(super) fn unmet(
        &self,
        now: u64,
        host: &Map<String, Value>,
        event: &Event,
    ) -> Result<Option<usize>, ConditionError> {
        if self.rule.conditions.is_empty() {
            return Ok(None);
        }
        let data = self.data(now, host, event);
        for (n, condition) in self.rule.conditions.iter().enumerate() {
            if !condition.holds(&data, JobStatus::Success)? {
                return Ok(Some(n + 1));
            }
        }
        Ok(None)
    }

    /// Take an event the rule fires for: what holds it back, or None when it
    /// is on its way.
    pub(super) fn admit(&mut self, now: u64, event: Event) -> Option<What> {
        if let Some((quiet, most)) = self.rule.on.settle {
            let quiet = now.saturating_add(ms(quiet));
            match &mut self.state.settling {
                Some(settling) => {
                    settling.event.merge(event);
                    settling.quiet = quiet;
                }
                None => {
                    self.state.settling = Some(Settling {
                        event,
                        quiet,
                        latest: now.saturating_add(ms(most)),
                    });
                }
            }
            self.dirty = true;
            return Some(What::Settling);
        }
        if now < self.cooled() {
            return Some(What::Cooldown);
        }
        if now < self.uncapped() {
            return Some(What::Capped);
        }
        self.queue(now, event)
    }

    /// When its cooldown is over.
    fn cooled(&self) -> u64 {
        let cooldown = ms(self.rule.on.cooldown);
        (self.state.last_fired).map_or(0, |last| last.saturating_add(cooldown))
    }

    /// When it may fire again under its hourly cap.
    fn uncapped(&self) -> u64 {
        let fired = &self.state.fired;
        (self.rule.max_per_hour)
            .and_then(|most| fired.get(fired.len().checked_sub(most as usize)?))
            .map_or(0, |first| first + HOUR)
    }

    /// When what settles is let go.
    pub(super) fn release(&self, settling: &Settling) -> u64 {
        let settled = settling.quiet.min(settling.latest);
        settled.max(self.cooled()).max(self.uncapped())
    }

    /// Put `event` in the line for a run. The rule has fired by this.
    pub(super) fn queue(&mut self, now: u64, event: Event) -> Option<What> {
        let state = &mut self.state;
        self.dirty = true;
        match self.rule.concurrency.then {
            Then::Merge | Then::Cancel => {
                if let Some(waiting) = state.waiting.back_mut() {
                    waiting.merge(event);
                    return Some(What::Merged);
                }
            }
            Then::Queue if state.waiting.len() >= MAX_WAITING => return Some(What::Full),
            Then::Queue => {}
        }
        state.waiting.push_back(event);
        state.last_fired = Some(now);
        if self.rule.max_per_hour.is_some() {
            state.fired.push_back(now);
            while state.fired.front().is_some_and(|first| first + HOUR <= now) {
                state.fired.pop_front();
            }
        }
        None
    }
}
