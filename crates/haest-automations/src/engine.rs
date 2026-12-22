//! The engine: rules armed, events in, effects out. It has no clock, no
//! disk and no threads. The program around it says what time it is and does
//! what the engine asks, so a test runs a week in a moment.

mod armed;
mod data;
mod effect;
mod exit;
mod hear;
mod outside;
mod polls;
mod run;
mod said;
mod sources;
mod state;
mod watch;

use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

use armed::{Armed, Live, ms};
pub use effect::{
    Answer, Effect, Entry, ExitStatus, Notice, Outcome, Over, SourceId, StepEnd, StepRef, What,
    Work,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sources::MINUTE;
pub use state::Saved;
use state::{Source, State};
use watch::Spans;

use crate::{Host, Rule, RuleError, rule::Trigger};

/// Runs rules. Every method takes the time, in ms since the epoch, and gives
/// back what to do; [`next_deadline`](Self::next_deadline) says when to call
/// [`tick`](Self::tick) again.
///
/// # Examples
///
/// ```
/// use haest_automations::{Effect, Engine, Host, Rule, StepEnd, Work};
///
/// let rule = Rule::from_yaml(
///     "name: hourly\non: { schedule: { every: 1h } }\nsteps:\n  - run: ./backup.sh\n",
///     &Host::new(),
/// )?;
/// let (start, hour) = (1_800_000_000_000, 60 * 60 * 1000);
/// let mut engine = Engine::new();
/// engine.add(start, rule);
/// assert_eq!(engine.next_deadline(), Some(start + hour));
///
/// let effects = engine.tick(start + hour);
/// let Some(Effect::Start { step, work: Work::Run { script, .. }, .. }) = effects.last() else {
///     panic!("it starts the command")
/// };
/// assert_eq!(script.run, "./backup.sh");
/// engine.step_ended(start + hour + 5_000, step, StepEnd::ok(Default::default()));
/// # Ok::<(), haest_automations::RuleError>(())
/// ```
#[derive(Debug, Default)]
pub struct Engine {
    rules: BTreeMap<String, Armed>,
    /// The host's own data for conditions.
    data: Map<String, Value>,
    /// The last one given out: no two starts of anything share one.
    token: u64,
    /// Which runs went when.
    spans: Spans,
    /// The latest time it was told.
    latest: u64,
    out: Out,
}

/// An entry of the log, and how often it came in a row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Logged {
    /// The entry; its time is that of the last one.
    pub entry: Entry,
    /// How often.
    pub times: u32,
}

/// The effects of the call that is going on.
#[derive(Debug, Default)]
struct Out {
    records: Vec<Effect>,
    /// What must come after the saves.
    then: Vec<Effect>,
    /// What the engine itself still has to tell its rules.
    inner: VecDeque<Inner>,
}

#[derive(Debug)]
enum Inner {
    Dispatch {
        kind: String,
        payload: Value,
        chain: Vec<String>,
    },
    /// An event of the program's own.
    Own {
        name: String,
        kind: String,
        data: Map<String, Value>,
        chain: Vec<String>,
    },
    /// A run of `rule` began, or ended.
    Run {
        rule: String,
        conclusion: Option<Outcome>,
        chain: Vec<String>,
    },
}

/// Why a rule was not run by hand.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RunError {
    /// No rule has that name.
    #[error("there is no rule `{rule}`")]
    #[non_exhaustive]
    NoRule {
        /// The name.
        rule: String,
    },
    /// The rule does not say it may be.
    #[error("`{rule}` has no `workflow_dispatch` under `on`, so it is not run by hand")]
    #[non_exhaustive]
    NotByHand {
        /// The rule.
        rule: String,
    },
    /// An input it does not take.
    #[error("it takes no input `{input}`")]
    #[non_exhaustive]
    UnknownInput {
        /// The input.
        input: String,
    },
    /// An input it needs.
    #[error("it needs the input `{input}`")]
    #[non_exhaustive]
    MissingInput {
        /// The input.
        input: String,
    },
    /// Its `stop-after` came: it only ends the runs it began.
    #[error("`{rule}` has stopped: its `stop-after` came")]
    #[non_exhaustive]
    Stopped {
        /// The rule.
        rule: String,
    },
    /// As many of its runs wait as may.
    #[error("too many runs of `{rule}` wait already")]
    #[non_exhaustive]
    Full {
        /// The rule.
        rule: String,
    },
    /// Its last run went well, or the rule is another one since.
    #[error("`{rule}` has no failed run to do again")]
    #[non_exhaustive]
    NothingToRerun {
        /// The rule.
        rule: String,
    },
    /// An input of another type.
    #[error("the input `{input}` is of another type")]
    #[non_exhaustive]
    WrongInput {
        /// The input.
        input: String,
    },
}

/// Where [`Engine::rerun`] begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Rerun {
    /// At the first step that failed, was stopped or did not come to run
    /// because of that. It reads what those before it gave.
    Failed,
    /// At the first step.
    All,
}

/// Where a rule stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Status {
    /// Whether it is paused.
    pub paused: bool,
    /// How many runs began.
    pub runs: u64,
    /// How many are going.
    pub running: usize,
    /// How many events wait for one of them to end.
    pub waiting: usize,
    /// When the last one began, in ms since the epoch.
    pub last_fired: Option<u64>,
    /// How many failed in a row.
    pub failures: u32,
    /// When a schedule of its comes next.
    pub next: Option<u64>,
}

impl Engine {
    /// One with no rules.
    pub fn new() -> Self {
        Self::default()
    }

    /// Data of the host's own, under a name it gave its [`Host::data`]. No
    /// rule reads any other name.
    pub fn set_data(&mut self, name: impl Into<String>, value: Value) {
        self.data.insert(name.into(), value);
    }

    /// Arm `rule`. One of the same name is replaced: its runs go on as they
    /// began, what waits is done the new way, how often it fired still
    /// counts, and what it was watching starts anew. A paused one stays
    /// paused, except when it was for conditions that could not be read. One
    /// that says the same stays as it is.
    pub fn add(&mut self, now: u64, rule: Rule) -> Vec<Effect> {
        let Some(name) = self.put(now, rule) else {
            return Vec::new();
        };
        self.start_sources(now, &name);
        self.finish(now)
    }

    /// `rule` in its place, with nothing started: its name, unless it is
    /// there as it is.
    fn put(&mut self, now: u64, rule: Rule) -> Option<String> {
        let name = rule.name.clone();
        let mut state = State {
            created: now,
            sources: (rule.on.triggers.iter())
                .map(|trigger| Source {
                    next: match trigger {
                        Trigger::Schedule(schedule) => schedule.first(now),
                        _ => None,
                    },
                    ..Source::default()
                })
                .collect(),
            ..State::default()
        };
        if let Some(old) = self.rules.get_mut(&name) {
            if *old.rule == rule {
                return None;
            }
            old.unlisten(&mut self.out);
            state = old.replaced_by(state);
        }
        self.insert(now, rule, state);
        Some(name)
    }

    /// Go on with rules as they were [saved](Effect::Save), all in one call:
    /// they may share a group, or wait for each other's runs. Steps the end
    /// of the last process cut off are started again where that does no harm
    /// ([`StepKind::repeatable`](crate::StepKind::repeatable)); the others
    /// count as failed.
    ///
    /// `rules` are [added](Self::add) before anything starts: the rules as
    /// they are to be by now. What waited for an older version is done by
    /// the new one, a run of it that was cut off is not gone on with, and a
    /// rule that was not saved begins.
    ///
    /// Beside what to do, these are the ones that do not load any more, each
    /// with why: `host` has lost something it uses.
    pub fn restore(
        &mut self,
        now: u64,
        saved: impl IntoIterator<Item = Saved>,
        rules: impl IntoIterator<Item = Rule>,
        host: &Host,
    ) -> (Vec<Effect>, Vec<(Saved, RuleError)>) {
        let (mut back, mut lost) = (Vec::new(), Vec::new());
        for saved in saved {
            match saved.load(host) {
                Ok((rule, state, cut_off)) => {
                    let name = rule.name.clone();
                    self.take_away(&name);
                    let by = state.seen.saturating_sub(now);
                    self.insert(now, rule, state);
                    if let Some(armed) = self.rules.get_mut(&name).filter(|_| by > MINUTE) {
                        armed.set_back(now, by);
                    }
                    if !cut_off.is_empty() {
                        self.out.tell(&name, Notice::MayHaveRun { steps: cut_off });
                    }
                    back.push(name);
                }
                Err(error) => lost.push((saved, error)),
            }
        }
        for rule in rules {
            if back.contains(&rule.name) {
                self.give_up(now, &rule);
            }
            back.extend(self.put(now, rule));
        }
        for name in back {
            self.start_sources(now, &name);
            let running = &self.rules[&name].state.running;
            for run in running.iter().map(|run| run.id).collect::<Vec<_>>() {
                self.advance(now, &name, run);
            }
        }
        (self.finish(now), lost)
    }

    /// End the runs of the version before `new`.
    fn give_up(&mut self, now: u64, new: &Rule) {
        let old = self.rules.get_mut(&new.name);
        let Some(armed) = old.filter(|armed| *armed.rule != *new) else {
            return;
        };
        for run in std::mem::take(&mut armed.state.running) {
            let what = What::Ran {
                run: run.id,
                conclusion: Outcome::Cancelled,
            };
            armed.note(now, &mut self.out, what);
        }
    }

    fn insert(&mut self, now: u64, rule: Rule, state: State) {
        let name = rule.name.clone();
        let live = (rule.on.triggers.iter().zip(&state.sources))
            .map(|(trigger, source)| Live {
                next: match trigger {
                    trigger if trigger.listens() && !source.over && !state.stopped => Some(now),
                    _ => None,
                },
                ..Live::default()
            })
            .collect();
        let old = self.rules.remove(&name);
        let mut armed = Armed {
            rule: Arc::new(rule),
            state,
            live,
            log: old.map_or_else(VecDeque::new, |old| old.log),
            dirty: true,
        };
        armed.stirred(now);
        self.rules.insert(name, armed);
    }

    /// Take a rule away with its log and what waits, and stop its runs.
    /// Nothing is said about it after this. Another rule of its group may
    /// start.
    pub fn remove(&mut self, now: u64, name: &str) -> Vec<Effect> {
        self.take_away(name);
        self.finish(now)
    }

    fn take_away(&mut self, name: &str) {
        if let Some(mut armed) = self.rules.remove(name) {
            armed.unlisten(&mut self.out);
            for run in &mut armed.state.running {
                run.stop(name, &mut self.out);
            }
        }
    }

    /// Hear nothing for a rule until it is [resumed](Self::resume). Its runs
    /// go on, and what waits for them stays; only a run by hand starts.
    pub fn pause(&mut self, now: u64, name: &str) -> Vec<Effect> {
        if let Some(armed) = self.rules.get_mut(name) {
            armed.pause(&mut self.out);
        }
        self.finish(now)
    }

    /// Go on with a paused rule.
    pub fn resume(&mut self, now: u64, name: &str) -> Vec<Effect> {
        if let Some(armed) = (self.rules.get_mut(name)).filter(|armed| armed.state.paused) {
            armed.state.paused = false;
            armed.state.errors = 0;
            armed.dirty = true;
            armed.stirred(now);
            self.start_sources(now, name);
        }
        self.finish(now)
    }

    /// The time went on; or the machine's clock was set back, and what the
    /// rules wait for moves with it.
    pub fn tick(&mut self, now: u64) -> Vec<Effect> {
        let by = self.latest.saturating_sub(now);
        if by > MINUTE {
            self.latest = now;
            self.spans.set_back(by);
            self.rules.values_mut().for_each(|a| a.set_back(now, by));
        }
        for name in self.rules.keys().cloned().collect::<Vec<_>>() {
            self.schedules(now, &name);
            self.start_sources(now, &name);
            self.went_quiet(now, &name);
            self.settled(now, &name);
            self.time_out(now, &name);
        }
        self.finish(now)
    }

    /// When [`tick`](Self::tick) has something to do next. A machine that
    /// sleeps stops most timers: look at the clock once a minute at least.
    pub fn next_deadline(&self) -> Option<u64> {
        self.rules.values().filter_map(Armed::deadline).min()
    }

    /// Stop the runs of a rule, all or the one with this number. What waits
    /// for them comes next.
    pub fn cancel(&mut self, now: u64, name: &str, run: Option<u64>) -> Vec<Effect> {
        if let Some(armed) = self.rules.get_mut(name) {
            armed.dirty = true;
            let mut going = Vec::new();
            for one in &mut armed.state.running {
                if run.is_none_or(|id| id == one.id) {
                    one.stop(name, &mut self.out);
                    going.push(one.id);
                }
            }
            for id in going {
                self.advance(now, name, id);
            }
        }
        self.finish(now)
    }

    /// The rules, by name.
    pub fn rules(&self) -> impl Iterator<Item = &Rule> {
        self.rules.values().map(|armed| &*armed.rule)
    }

    /// Where a rule stands; None when there is no such rule.
    pub fn status(&self, name: &str) -> Option<Status> {
        let state = &self.rules.get(name)?.state;
        Some(Status {
            paused: state.paused,
            runs: state.runs,
            running: state.running.len(),
            waiting: state.waiting.len() + usize::from(state.settling.is_some()),
            last_fired: state.last_fired,
            failures: state.failures,
            next: state.sources.iter().filter_map(|s| s.next).min(),
        })
    }

    /// The last 100 things that happened to a rule, oldest first. The same
    /// one again is counted, not repeated.
    pub fn log(&self, name: &str) -> impl Iterator<Item = &Logged> {
        self.rules
            .get(name)
            .into_iter()
            .flat_map(|armed| &armed.log)
    }

    /// Everything a call led to: what waits is started, what the engine has
    /// to tell its own rules is told, and the effects are put in order.
    fn finish(&mut self, now: u64) -> Vec<Effect> {
        self.latest = self.latest.max(now);
        for armed in self.rules.values_mut() {
            armed.stop_when_due(now, &mut self.out);
        }
        loop {
            self.start_waiting(now);
            match self.out.inner.pop_front() {
                Some(inner) => self.tell_rules(now, &inner),
                None => break,
            }
        }
        self.note_queued(now);
        self.drop_the_over();
        let mut effects = std::mem::take(&mut self.out.records);
        for (name, armed) in &mut self.rules {
            if std::mem::take(&mut armed.dirty) {
                armed.state.seen = now;
                effects.push(Effect::Save(Saved {
                    name: name.clone(),
                    yaml: armed.rule.yaml.clone(),
                    state: Box::new(armed.state.clone()),
                }));
            }
        }
        effects.append(&mut self.out.then);
        effects
    }

    fn drop_the_over(&mut self) {
        let over: Vec<_> = (self.rules.iter())
            .filter_map(|(name, armed)| Some((name.clone(), armed.over()?)))
            .collect();
        for (name, why) in over {
            if let Some(mut armed) = self.rules.remove(&name) {
                armed.unlisten(&mut self.out);
                let rule = Arc::unwrap_or_clone(armed.rule);
                self.out.then.push(Effect::Over { rule, why });
            }
        }
    }

    fn token(&mut self) -> u64 {
        self.token += 1;
        self.token
    }
}

impl Out {
    fn tell(&mut self, rule: &str, notice: Notice) {
        let rule = rule.to_string();
        self.then.push(Effect::Tell { rule, notice });
    }
}

#[cfg(test)]
mod tests;
