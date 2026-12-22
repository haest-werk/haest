//! A rule in the engine: where it stands, its log and its deadlines.

use std::{collections::VecDeque, sync::Arc};

use super::{
    Effect, Entry, Logged, Out, Over, What, data,
    state::{Event, State},
};
use crate::{
    Rule,
    rule::{Schedule, Stop, Trigger},
};

/// The most entries of a rule's log the engine keeps.
const MAX_LOG: usize = 100;

/// A rule and where it stands.
#[derive(Debug)]
pub(super) struct Armed {
    pub(super) rule: Arc<Rule>,
    pub(super) state: State,
    pub(super) live: Vec<Live>,
    pub(super) log: VecDeque<Logged>,
    /// Its state is to be saved.
    pub(super) dirty: bool,
}

/// What a source is doing in this process.
#[derive(Debug, Default)]
pub(super) struct Live {
    /// When to poll, or to start a command again.
    pub(super) next: Option<u64>,
    /// A poll is out, or the command runs.
    pub(super) busy: bool,
    /// How often it failed in a row.
    pub(super) failures: u32,
    /// What its [`SourceId`] has while it is busy, else 0.
    pub(super) token: u64,
}

impl Armed {
    pub(super) fn note(&mut self, now: u64, out: &mut Out, what: What) {
        if let Some(last) = self.log.back_mut().filter(|last| last.entry.what == what) {
            last.times = last.times.saturating_add(1);
            last.entry.at = now;
            return;
        }
        let entry = Entry {
            at: now,
            rule: self.rule.name.clone(),
            what,
        };
        if self.log.len() == MAX_LOG {
            self.log.pop_front();
        }
        self.log.push_back(Logged {
            entry: entry.clone(),
            times: 1,
        });
        out.records.push(Effect::Record(entry));
    }

    pub(super) fn pause(&mut self, out: &mut Out) {
        self.unlisten(out);
        self.state.paused = true;
        self.dirty = true;
    }

    /// When its `stop-after` comes.
    pub(super) fn stops(&self) -> Option<u64> {
        self.rule.on.stop.map(|stop| match stop {
            Stop::After(length) => self.state.created.saturating_add(ms(length)),
            Stop::At(at) => at,
        })
    }

    /// Why it is over, when it is: nothing of it goes on, and its time is up
    /// or nothing can wake it.
    pub(super) fn over(&self, now: u64) -> Option<Over> {
        let state = &self.state;
        if !state.running.is_empty() {
            return None;
        }
        if self.stops().is_some_and(|stop| stop <= now) {
            return Some(Over::StopAfter);
        }
        let nothing = state.waiting.is_empty() && state.settling.is_none();
        let dead = (self.rule.on.triggers.iter().zip(&state.sources)).all(|(t, s)| match t {
            Trigger::Schedule(_) => s.next.is_none(),
            Trigger::Command { .. } | Trigger::Job { .. } => s.over,
            _ => false,
        });
        (nothing && dead).then_some(Over::NothingLeft)
    }

    pub(super) fn deadline(&self) -> Option<u64> {
        let state = &self.state;
        let mut times: Vec<u64> = state.sources.iter().filter_map(|s| s.next).collect();
        if !state.paused {
            times.extend(
                (self.live.iter())
                    .filter(|l| !l.busy)
                    .filter_map(|l| l.next),
            );
            times.extend((state.settling.as_ref()).map(|s| self.release(s)));
        }
        if state.running.is_empty() {
            times.extend(self.stops());
        }
        for run in &state.running {
            times.extend(run.timeouts(&self.rule));
        }
        times.into_iter().min()
    }

    pub(super) fn event(&self, now: u64, source: usize, chain: Vec<String>) -> Event {
        Event {
            at: now,
            source,
            data: data::empty_event(&self.rule, source, now),
            item: None,
            inputs: data::default_inputs(&self.rule),
            chain,
            fresh: true,
        }
    }
}

impl Schedule {
    /// The first time after `now`.
    pub(super) fn first(&self, now: u64) -> Option<u64> {
        match self {
            Self::Cron(cron, zone) => cron.next_after(now, *zone),
            Self::Every(length) => now.checked_add(ms(*length)),
            // One that is past already is run once, late.
            Self::At(at) => Some(*at),
        }
    }
}

pub(super) fn ms(length: std::time::Duration) -> u64 {
    u64::try_from(length.as_millis()).unwrap_or(u64::MAX)
}
