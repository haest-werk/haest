//! What the engine knows about a rule beside the rule: the part that must
//! outlive the process.

use std::{collections::VecDeque, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::watch::join;
use super::{Outcome, Rerun, StepEnd};
use crate::{Host, Rule, RuleError, Zone, condition::JobStatus, rule::Action};

/// The most of a text an event or a step's output keeps, in bytes.
pub(super) const MAX_TEXT: usize = 64 * 1024;

/// The most earlier events an event carries when several became one.
const MAX_EARLIER: usize = 20;

/// Everything kept of a rule, to go on from after a restart. A program
/// stores it as it is, with `serde`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub(super) name: String,
    pub(super) yaml: String,
    pub(super) state: Box<State>,
}

impl Saved {
    /// The rule, how it stood, and the steps that were cut off and may have
    /// run.
    pub(super) fn load(&self, host: &Host) -> Result<(Rule, State, Vec<String>), RuleError> {
        let rule = Rule::from_yaml(&self.yaml, host)?;
        let mut state = (*self.state).clone();
        (state.sources).resize_with(rule.on.triggers.len(), Source::default);
        let mut cut_off = Vec::new();
        for run in &mut state.running {
            if let Some(yaml) = &run.yaml {
                run.rule = Some(Arc::new(Rule::from_yaml(yaml, host)?));
            }
            let own = run.rule.clone();
            let own = own.as_deref().unwrap_or(&rule);
            run.steps.resize_with(own.steps.len(), Default::default);
            cut_off.extend(run.cut_off(own));
        }
        let steps = rule.steps.len();
        state.unwell.take_if(|run| run.steps.len() != steps);
        Ok((rule, state, cut_off))
    }

    /// The rule's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The rule itself.
    pub fn yaml(&self) -> &str {
        &self.yaml
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct State {
    pub(super) created: u64,
    /// When it was saved.
    pub(super) seen: u64,
    /// How many runs began.
    pub(super) runs: u64,
    /// When it fired in the last hour, oldest first.
    pub(super) fired: VecDeque<u64>,
    pub(super) last_fired: Option<u64>,
    /// Runs that failed in a row, and conditions that could not be read.
    pub(super) failures: u32,
    pub(super) errors: u32,
    pub(super) paused: bool,
    /// Its `stop-after` came.
    pub(super) stopped: bool,
    pub(super) sources: Vec<Source>,
    pub(super) settling: Option<Settling>,
    /// The events that wait for a run of the group to end.
    pub(super) waiting: VecDeque<Event>,
    pub(super) running: Vec<Run>,
    /// The last run that ended, when it did not go well, to run again.
    pub(super) unwell: Option<Box<Run>>,
    pub(super) spent: Spent,
}

/// What a rule's steps cost, on the last day of this machine's clock they
/// did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Spent {
    day: Option<chrono::NaiveDate>,
    usd: f64,
}

impl Spent {
    pub(super) fn today(&self, now: u64) -> f64 {
        if self.day >= Zone::local().day(now) {
            self.usd
        } else {
            0.0
        }
    }

    /// The clock was set back to `now`: a day that is to come is today.
    pub(super) fn set_back(&mut self, now: u64) {
        self.day = self.day.min(Zone::local().day(now));
    }

    pub(super) fn add(&mut self, now: u64, usd: f64) {
        let usd = (self.today(now) + usd).min(f64::MAX);
        let day = self.day.max(Zone::local().day(now));
        *self = Self { day, usd };
    }
}

/// One trigger's state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Source {
    /// A schedule's next time. None: it has none left.
    pub(super) next: Option<u64>,
    /// A poll that fires on the rise: it has fired for what holds now. One
    /// that fires on a change: there is one it has not fired for.
    pub(super) level: bool,
    /// Since when it holds, for `for`.
    pub(super) since: Option<u64>,
    /// The last event, `prev` to a condition. What a command printed since
    /// something else was saved is not: it prints anew after a restart.
    pub(super) last: Option<Value>,
    /// The items seen, oldest first; None before the first answer.
    pub(super) seen: Option<VecDeque<String>>,
    /// What tells the last answer from another one.
    pub(super) digest: Option<u64>,
    /// It ended by itself, and is not started again.
    pub(super) over: bool,
}

/// An event that waits until no more come.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Settling {
    pub(super) event: Event,
    /// When to stop waiting: after a quiet while, and in any case.
    pub(super) quiet: u64,
    pub(super) latest: u64,
}

/// Something a rule heard. It has all a run needs: the rule may have other
/// triggers by then.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Event {
    pub(super) at: u64,
    /// The trigger it came from, while the rule hears it.
    #[serde(skip)]
    pub(super) source: usize,
    /// What a condition reads as `event`.
    pub(super) data: Map<String, Value>,
    /// The same of the one before it.
    pub(super) prev: Option<Value>,
    /// The new item, with `poll.each`.
    pub(super) item: Option<Value>,
    pub(super) inputs: Map<String, Value>,
    /// Somebody asked for this run.
    pub(super) by_hand: bool,
    /// The rules whose runs led to it.
    pub(super) chain: Vec<String>,
    /// For a run that goes on from an earlier one: how its steps stand.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) steps: Vec<StepState>,
    /// It has not been noted yet that it waits.
    #[serde(skip)]
    pub(super) fresh: bool,
}

impl Event {
    /// Whether it is a run of its own: made one with another, an item or
    /// somebody's inputs would be lost.
    pub(super) fn alone(&self) -> bool {
        self.by_hand || self.item.is_some()
    }

    /// Without `fields`, in the event and the one before it.
    pub(super) fn without(mut self, fields: &[&str]) -> Self {
        for data in [
            Some(&mut self.data),
            self.prev.as_mut().and_then(Value::as_object_mut),
        ] {
            for (name, value) in data.into_iter().flatten() {
                if fields.contains(&name.as_str()) {
                    *value = Value::Null;
                }
            }
        }
        self
    }

    /// `later` in this one's place, with this one among its `earlier`.
    pub(super) fn merge(&mut self, mut later: Self) {
        let mut before = std::mem::take(&mut self.data);
        let list = |data: &mut Map<String, Value>| match data.remove("earlier") {
            Some(Value::Array(list)) => list,
            _ => Vec::new(),
        };
        let count =
            |data: &Map<String, Value>| (data.get("count").and_then(Value::as_u64)).unwrap_or(1);
        let total = count(&before) + count(&later.data);
        let mut earlier = list(&mut before);
        earlier.push(before.into());
        earlier.append(&mut list(&mut later.data));
        let mut size = 0;
        let kept = (earlier.iter().rev().take(MAX_EARLIER))
            .take_while(|e| {
                size += e.to_string().len();
                size <= MAX_TEXT
            })
            .count();
        earlier.drain(..earlier.len() - kept);
        later.data.insert("earlier".into(), earlier.into());
        later.data.insert("count".into(), total.into());
        join(&mut later.chain, &self.chain);
        later.prev = self.prev.take();
        later.fresh = self.fresh;
        later.at = self.at;
        *self = later;
    }
}

/// One run of a rule's steps.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Run {
    pub(super) id: u64,
    /// The rule as it was when the run began, when it is another one now.
    pub(super) yaml: Option<String>,
    #[serde(skip)]
    pub(super) rule: Option<Arc<Rule>>,
    pub(super) event: Event,
    /// The step whose turn it is.
    pub(super) at: usize,
    pub(super) steps: Vec<StepState>,
    pub(super) failed: bool,
    pub(super) cancelled: bool,
    /// The step whose turn it was then.
    pub(super) stopped_at: usize,
    /// A step ended it before its last one.
    pub(super) left: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) enum StepState {
    #[default]
    Waiting,
    Running {
        #[serde(default)]
        since: u64,
        /// It was told to stop.
        #[serde(default)]
        told: bool,
        #[serde(skip)]
        token: u64,
    },
    Ended {
        outcome: Outcome,
        #[serde(default)]
        outputs: Map<String, Value>,
    },
}

impl StepState {
    pub(super) fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }
}

impl State {
    /// Every time kept, `by` ms earlier; a schedule's next is its rule's to
    /// find.
    pub(super) fn set_back(&mut self, by: u64) {
        let events = (self.waiting.iter_mut()).chain(self.settling.as_mut().map(|s| &mut s.event));
        let mut times: Vec<_> = events.map(|event| &mut event.at).collect();
        times.push(&mut self.created);
        times.extend(&mut self.fired);
        times.extend(&mut self.last_fired);
        times.extend(self.sources.iter_mut().filter_map(|s| s.since.as_mut()));
        let steps = self.running.iter_mut().flat_map(|run| &mut run.steps);
        times.extend(steps.filter_map(|step| match step {
            StepState::Running { since, .. } => Some(since),
            _ => None,
        }));
        times
            .into_iter()
            .for_each(|time| *time = time.saturating_sub(by));
        if let Some(settling) = &mut self.settling {
            settling.quiet = settling.quiet.saturating_sub(by);
            settling.latest = settling.latest.saturating_sub(by);
        }
    }
}

impl Run {
    /// The group it is in: that of the rule it began as.
    pub(super) fn group<'a>(&'a self, rule: &'a Rule) -> &'a str {
        &self.rule.as_deref().unwrap_or(rule).concurrency.group
    }

    pub(super) fn status(&self) -> JobStatus {
        match self {
            Self {
                cancelled: true, ..
            } => JobStatus::Cancelled,
            Self { failed: true, .. } => JobStatus::Failure,
            Self { left: true, .. } => JobStatus::Left,
            _ => JobStatus::Success,
        }
    }

    pub(super) fn conclusion(&self) -> Outcome {
        match self.status() {
            JobStatus::Cancelled => Outcome::Cancelled,
            JobStatus::Failure => Outcome::Failure,
            JobStatus::Success | JobStatus::Left => Outcome::Success,
        }
    }

    /// What `steps` is to an expression: those with an id that have ended.
    pub(super) fn steps_data(&self, rule: &Rule) -> Value {
        let ended = rule
            .steps
            .iter()
            .zip(&self.steps)
            .filter_map(|(step, state)| {
                let StepState::Ended { outcome, outputs } = state else {
                    return None;
                };
                let conclusion = match outcome {
                    Outcome::Failure if step.continue_on_error => Outcome::Success,
                    other => *other,
                };
                let data = json!({
                    "outcome": outcome.as_str(),
                    "conclusion": conclusion.as_str(),
                    "outputs": outputs,
                });
                Some((step.id.clone()?, data))
            });
        Value::Object(ended.collect())
    }

    /// Whether the step at `at` failed, and may not.
    pub(super) fn spoiled_by(&self, rule: &Rule, at: usize) -> bool {
        let failed = |outcome| matches!(outcome, Outcome::Failure);
        matches!(&self.steps[at], StepState::Ended { outcome, .. } if failed(*outcome))
            && !rule.steps[at].continue_on_error
    }

    /// The event of this run, for one that does it again.
    pub(super) fn again(mut self, rule: &Rule, from: Rerun) -> Event {
        let well = |at: &usize| match &self.steps[*at] {
            StepState::Ended { outcome, .. } => match outcome {
                Outcome::Cancelled => !self.cancelled,
                // It was not its `if` that kept it from running.
                Outcome::Skipped => !(self.cancelled && *at >= self.stopped_at),
                _ => !self.spoiled_by(rule, *at),
            },
            _ => false,
        };
        let done = (0..self.steps.len()).take_while(well).count();
        self.steps.truncate(match from {
            Rerun::Failed => done,
            Rerun::All => 0,
        });
        Event {
            steps: self.steps,
            by_hand: true,
            fresh: true,
            ..self.event
        }
    }

    pub(super) fn end(&mut self, at: usize, outcome: Outcome, outputs: Map<String, Value>) {
        self.steps[at] = StepState::Ended { outcome, outputs };
    }

    /// The steps a crash cut off: started again when that does no harm, else
    /// failed. These are the names of the failed.
    pub(super) fn cut_off(&mut self, rule: &Rule) -> Vec<String> {
        let mut lost = Vec::new();
        for (at, step) in rule.steps.iter().enumerate() {
            let StepState::Running { told, .. } = self.steps[at] else {
                continue;
            };
            match step.action {
                _ if told => self.end(at, Outcome::Cancelled, Map::new()),
                Action::Uses {
                    repeatable: true, ..
                } => {
                    self.steps[at] = StepState::Waiting;
                    self.at = self.at.min(at);
                }
                _ => {
                    lost.push(step.label.clone());
                    self.end(at, Outcome::Failure, Map::new());
                    self.failed |= !step.background && !step.continue_on_error;
                }
            }
        }
        lost
    }
}

impl StepEnd {
    /// Its outputs, each text cut to what is kept of one.
    pub(super) fn capped_outputs(&mut self) -> Map<String, Value> {
        let mut outputs = std::mem::take(&mut self.outputs);
        for value in outputs.values_mut() {
            if let Value::String(text) = value {
                *text = capped(text);
            }
        }
        outputs
    }
}

/// The head and the tail of a text that is too long.
pub(super) fn capped(text: &str) -> String {
    if text.len() <= MAX_TEXT {
        return text.to_string();
    }
    let half = MAX_TEXT / 2;
    let head = &text[..text.floor_char_boundary(half)];
    let tail = &text[text.ceil_char_boundary(text.len() - half)..];
    let left_out = text.len() - head.len() - tail.len();
    format!("{head}\n[... {left_out} bytes left out ...]\n{tail}")
}
