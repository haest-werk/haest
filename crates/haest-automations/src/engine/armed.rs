//! A rule in the engine: where it stands, its log and its deadlines.

use std::{collections::VecDeque, sync::Arc};

use super::{
    Effect, Entry, Logged, Out, Over, What, data,
    hear::MAX_ERRORS,
    state::{Event, Run, State},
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
    /// What its [`SourceId`](super::SourceId) has while it is busy, else 0.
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

    /// What goes on when `new`, the state of another version of the rule,
    /// takes this one's place.
    pub(super) fn replaced_by(&mut self, new: State) -> State {
        let old = std::mem::take(&mut self.state);
        let mut state = State {
            created: new.created,
            sources: new.sources,
            stopped: false,
            paused: old.paused && old.errors < MAX_ERRORS,
            errors: 0,
            unwell: None,
            ..old
        };
        for run in &mut state.running {
            run.yaml.get_or_insert_with(|| self.rule.yaml.clone());
            run.rule.get_or_insert_with(|| self.rule.clone());
        }
        // One that was to go on from a step has other steps before it now.
        (state.waiting.iter_mut()).for_each(|event| event.steps.clear());
        state
    }

    /// The clock was set back by `by` ms. With it goes every time kept, or
    /// the rule would wait for one that is far off now.
    pub(super) fn set_back(&mut self, now: u64, by: u64) {
        self.state.set_back(by);
        self.state.spent.set_back(now);
        for next in self.live.iter_mut().filter_map(|l| l.next.as_mut()) {
            *next = next.saturating_sub(by);
        }
        let schedules = self.rule.on.triggers.iter().zip(&mut self.state.sources);
        for (trigger, source) in schedules {
            source.next = source.next.and_then(|next| match trigger {
                Trigger::Schedule(Schedule::Every(_)) => Some(next.saturating_sub(by)),
                Trigger::Schedule(schedule) => schedule.first(now),
                _ => None,
            });
        }
        self.dirty = true;
    }

    /// Something came from one of its triggers: what waits for them to be
    /// quiet waits anew.
    pub(super) fn stirred(&mut self, now: u64) {
        for (trigger, live) in self.rule.on.triggers.iter().zip(&mut self.live) {
            if let Trigger::Quiet { after } = trigger {
                live.next = (!self.state.stopped).then(|| now.saturating_add(ms(*after)));
            }
        }
    }

    /// The first event that waits and may start.
    pub(super) fn first_waiting(&self) -> Option<usize> {
        let paused = self.state.paused;
        (self.state.waiting.iter()).position(|event| !paused || event.by_hand)
    }

    pub(super) fn run_mut(&mut self, id: u64) -> Option<&mut Run> {
        self.state.running.iter_mut().find(|run| run.id == id)
    }

    /// When its `stop-after` comes.
    fn stops(&self) -> Option<u64> {
        self.rule.on.stop.map(|stop| match stop {
            Stop::After(length) => self.state.created.saturating_add(ms(length)),
            Stop::At(at) => at,
        })
    }

    /// Hear and begin nothing more when its `stop-after` is here.
    pub(super) fn stop_when_due(&mut self, now: u64, out: &mut Out) {
        if self.state.stopped || self.stops().is_none_or(|stop| stop > now) {
            return;
        }
        self.unlisten(out);
        self.live.iter_mut().for_each(|live| live.next = None);
        self.state.sources.iter_mut().for_each(|s| s.next = None);
        self.state.waiting.clear();
        self.state.settling = None;
        self.state.stopped = true;
        self.dirty = true;
    }

    /// Why it is over, when it is: nothing of it goes on, and its time is up
    /// or nothing can wake it.
    pub(super) fn over(&self) -> Option<Over> {
        let state = &self.state;
        if !state.running.is_empty() {
            return None;
        }
        if state.stopped {
            return Some(Over::StopAfter);
        }
        let nothing = state.waiting.is_empty() && state.settling.is_none();
        let dead = (self.rule.on.triggers.iter().zip(&state.sources)).all(|(t, s)| match t {
            Trigger::Schedule(_) => s.next.is_none(),
            Trigger::Command { .. } | Trigger::Job { .. } | Trigger::Process { .. } => s.over,
            // Quiet of what is over says nothing.
            Trigger::Quiet { .. } => true,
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
        times.extend(self.stops().filter(|_| !state.stopped));
        for run in &state.running {
            times.extend(run.timeouts(&self.rule));
        }
        times.into_iter().min()
    }

    pub(super) fn event(&self, now: u64, source: usize, chain: Vec<String>) -> Event {
        let trigger = self.rule.on.triggers[source].name();
        Event {
            at: now,
            source,
            data: data::empty_event(&self.rule, trigger.into(), data::time(now)),
            prev: self.state.sources[source].last.clone(),
            inputs: data::default_inputs(&self.rule),
            chain,
            fresh: true,
            ..Event::default()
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
