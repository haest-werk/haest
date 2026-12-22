//! The engine: rules armed, events in, effects out. It has no clock, no
//! disk and no threads. The program around it says what time it is and does
//! what the engine asks, so a test runs a week in a moment.

mod armed;
mod data;
mod effect;
mod hear;
mod outside;
mod polls;
mod run;
mod sources;
mod state;

use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

use armed::{Armed, Live, ms};
pub use effect::{
    Answer, Effect, Entry, Notice, Outcome, Over, SourceId, StepEnd, StepRef, What, Work,
};
use serde_json::{Map, Value};
pub use state::Saved;
use state::{Source, State};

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
/// let Some(Effect::Start { step, work: Work::Run { shell, .. }, .. }) = effects.last() else {
///     panic!("it starts the command")
/// };
/// assert_eq!(shell.run, "./backup.sh");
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
    out: Out,
}

/// An entry of the log, and how often it came in a row.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    NoRule {
        /// The name.
        rule: String,
    },
    /// The rule does not say it may be.
    #[error("`{rule}` has no `workflow_dispatch` under `on`, so it is not run by hand")]
    NotByHand {
        /// The rule.
        rule: String,
    },
    /// An input it does not take.
    #[error("it takes no input `{input}`")]
    UnknownInput {
        /// The input.
        input: String,
    },
    /// An input it needs.
    #[error("it needs the input `{input}`")]
    MissingInput {
        /// The input.
        input: String,
    },
    /// An input of another type.
    #[error("the input `{input}` is of another type")]
    WrongInput {
        /// The input.
        input: String,
    },
}

/// Where a rule stands.
#[derive(Debug, Clone, PartialEq, Eq)]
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

    /// Data of the host's own, under a name it gave its [`Host::data`].
    pub fn set_data(&mut self, name: impl Into<String>, value: Value) {
        self.data.insert(name.into(), value);
    }

    /// Arm `rule`. One of the same name is replaced: its runs go on as they
    /// began, how often it fired still counts, and what it was watching
    /// starts anew. One that says the same stays as it is.
    pub fn add(&mut self, now: u64, rule: Rule) -> Vec<Effect> {
        let name = rule.name.clone();
        let mut state = State {
            created: now,
            ..State::default()
        };
        if let Some(old) = self.rules.get_mut(&name) {
            if *old.rule == rule {
                return Vec::new();
            }
            old.unlisten(&mut self.out);
            state.runs = old.state.runs;
            state.fired = std::mem::take(&mut old.state.fired);
            state.last_fired = old.state.last_fired;
            state.running = std::mem::take(&mut old.state.running);
            for run in &mut state.running {
                run.yaml.get_or_insert_with(|| old.rule.yaml.clone());
                run.rule.get_or_insert_with(|| old.rule.clone());
            }
        }
        state.sources = (rule.on.triggers.iter())
            .map(|trigger| Source {
                next: match trigger {
                    Trigger::Schedule(schedule) => schedule.first(now),
                    _ => None,
                },
                ..Source::default()
            })
            .collect();
        self.arm(now, rule, state, false);
        self.finish(now)
    }

    /// Go on with a rule as it was [saved](Effect::Save). Steps the end of
    /// the last process cut off are started again where that does no harm
    /// ([`StepKind::repeatable`](crate::StepKind::repeatable)); the others
    /// count as failed.
    ///
    /// # Errors
    ///
    /// The rule does not load any more: `host` has lost something it uses.
    pub fn restore(
        &mut self,
        now: u64,
        saved: Saved,
        host: &Host,
    ) -> Result<Vec<Effect>, RuleError> {
        let rule = Rule::from_yaml(&saved.yaml, host)?;
        let mut state = saved.state;
        for run in &mut state.running {
            if let Some(yaml) = &run.yaml {
                run.rule = Some(Arc::new(Rule::from_yaml(yaml, host)?));
            }
        }
        state
            .sources
            .resize_with(rule.on.triggers.len(), Source::default);
        self.arm(now, rule, state, true);
        Ok(self.finish(now))
    }

    /// `restored`: its runs are those of a process that is gone.
    fn arm(&mut self, now: u64, rule: Rule, mut state: State, restored: bool) {
        let name = rule.name.clone();
        let rule = Arc::new(rule);
        let mut lost = Vec::new();
        for run in state.running.iter_mut().filter(|_| restored) {
            let own = run.rule.clone().unwrap_or_else(|| rule.clone());
            run.steps.resize_with(own.steps.len(), Default::default);
            lost.extend(run.cut_off(&own));
        }
        let live = (rule.on.triggers.iter())
            .map(|trigger| Live {
                next: matches!(
                    trigger,
                    Trigger::Poll(_) | Trigger::Command { .. } | Trigger::Job { .. }
                )
                .then_some(now),
                ..Live::default()
            })
            .collect();
        let log = (self.rules.remove(&name)).map_or_else(VecDeque::new, |old| old.log);
        if !lost.is_empty() {
            self.out.tell(&name, Notice::MayHaveRun { steps: lost });
        }
        let armed = Armed {
            rule,
            state,
            live,
            log,
            dirty: true,
        };
        self.rules.insert(name.clone(), armed);
        self.start_sources(now, &name);
        let going: Vec<_> = (self.rules[&name].state.running.iter())
            .map(|r| r.id)
            .collect();
        for run in going {
            self.advance(now, &name, run);
        }
    }

    /// Take a rule away and stop its runs. Nothing is said about it after
    /// this.
    pub fn remove(&mut self, name: &str) -> Vec<Effect> {
        if let Some(mut armed) = self.rules.remove(name) {
            armed.unlisten(&mut self.out);
            for run in &mut armed.state.running {
                run.stop(name, &mut self.out);
            }
        }
        std::mem::take(&mut self.out.then)
    }

    /// Hear nothing for a rule until it is [resumed](Self::resume). Its runs
    /// go on.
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
            self.start_sources(now, name);
        }
        self.finish(now)
    }

    /// The time went on.
    pub fn tick(&mut self, now: u64) -> Vec<Effect> {
        for name in self.rules.keys().cloned().collect::<Vec<_>>() {
            self.schedules(now, &name);
            self.start_sources(now, &name);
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

    /// Stop the runs of a rule, all or the one with this number.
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

    /// The last things that happened to a rule, oldest first.
    pub fn log(&self, name: &str) -> impl Iterator<Item = &Logged> {
        self.rules
            .get(name)
            .into_iter()
            .flat_map(|armed| &armed.log)
    }

    /// Everything a call led to: what waits is started, what the engine has
    /// to tell its own rules is told, and the effects are put in order.
    fn finish(&mut self, now: u64) -> Vec<Effect> {
        loop {
            self.start_waiting(now);
            match self.out.inner.pop_front() {
                Some(inner) => self.tell_rules(now, &inner),
                None => break,
            }
        }
        self.note_queued(now);
        self.drop_the_over(now);
        let mut effects = std::mem::take(&mut self.out.records);
        for (name, armed) in &mut self.rules {
            if std::mem::take(&mut armed.dirty) {
                effects.push(Effect::Save(Box::new(Saved {
                    name: name.clone(),
                    yaml: armed.rule.yaml.clone(),
                    state: armed.state.clone(),
                })));
            }
        }
        effects.append(&mut self.out.then);
        effects
    }

    fn drop_the_over(&mut self, now: u64) {
        let over: Vec<_> = (self.rules.iter())
            .filter_map(|(name, armed)| Some((name.clone(), armed.over(now)?)))
            .collect();
        for (rule, why) in over {
            if let Some(mut armed) = self.rules.remove(&rule) {
                armed.unlisten(&mut self.out);
            }
            self.out.then.push(Effect::Over { rule, why });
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
