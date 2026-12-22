//! What the engine knows about a rule beside the rule: the part that must
//! outlive the process.

use std::{collections::VecDeque, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{Outcome, StepEnd};
use crate::{JobStatus, Rule, rule::Action};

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
    pub(super) state: State,
}

impl Saved {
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
    /// How many runs began.
    pub(super) runs: u64,
    /// When it fired in the last hour, oldest first.
    pub(super) fired: VecDeque<u64>,
    pub(super) last_fired: Option<u64>,
    /// Runs that failed in a row, and conditions that could not be read.
    pub(super) failures: u32,
    pub(super) errors: u32,
    pub(super) paused: bool,
    pub(super) sources: Vec<Source>,
    pub(super) settling: Option<Settling>,
    /// The events that wait for a run of the group to end.
    pub(super) waiting: VecDeque<Event>,
    pub(super) running: Vec<Run>,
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
    /// The last event, `prev` to a condition.
    pub(super) last: Option<Value>,
    /// The items seen, oldest first; None before the first answer.
    pub(super) seen: Option<VecDeque<String>>,
    /// What tells the last answer from another one.
    pub(super) digest: Option<u64>,
    /// It ended by itself, and is not started again.
    pub(super) over: bool,
}

/// An event that waits until no more come.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Settling {
    pub(super) event: Event,
    /// When to stop waiting: after a quiet while, and in any case.
    pub(super) quiet: u64,
    pub(super) latest: u64,
}

/// Something a rule heard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Event {
    pub(super) at: u64,
    /// The trigger it came from.
    pub(super) source: usize,
    /// What a condition reads as `event`.
    pub(super) data: Map<String, Value>,
    /// The new item, with `poll.each`.
    pub(super) item: Option<Value>,
    pub(super) inputs: Map<String, Value>,
    /// The rules whose runs led to it.
    pub(super) chain: Vec<String>,
    /// It has not been noted yet that it waits.
    #[serde(skip)]
    pub(super) fresh: bool,
}

impl Event {
    /// `later` in this one's place, with this one among its `earlier`.
    pub(super) fn merge(&mut self, mut later: Self) {
        let mut before = std::mem::take(&mut self.data);
        let list = |data: &mut Map<String, Value>| match data.remove("earlier") {
            Some(Value::Array(list)) => list,
            _ => Vec::new(),
        };
        let count = |data: &Map<String, Value>| data["count"].as_u64().unwrap_or(1);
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
        for rule in std::mem::take(&mut self.chain) {
            if !later.chain.contains(&rule) {
                later.chain.push(rule);
            }
        }
        later.fresh = self.fresh;
        later.at = self.at;
        *self = later;
    }
}

/// One run of a rule's steps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) enum StepState {
    #[default]
    Waiting,
    Running {
        since: u64,
        /// It was told to stop.
        told: bool,
        #[serde(skip)]
        token: u64,
    },
    Ended {
        outcome: Outcome,
        outputs: Map<String, Value>,
    },
}

impl StepState {
    pub(super) fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }
}

impl Run {
    pub(super) fn status(&self) -> JobStatus {
        match (self.cancelled, self.failed) {
            (true, _) => JobStatus::Cancelled,
            (_, true) => JobStatus::Failure,
            _ => JobStatus::Success,
        }
    }

    pub(super) fn conclusion(&self) -> Outcome {
        match self.status() {
            JobStatus::Cancelled => Outcome::Cancelled,
            JobStatus::Failure => Outcome::Failure,
            JobStatus::Success => Outcome::Success,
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

    pub(super) fn end(&mut self, at: usize, outcome: Outcome, outputs: Map<String, Value>) {
        self.steps[at] = StepState::Ended { outcome, outputs };
    }

    /// The steps a crash cut off: started again when that does no harm, else
    /// failed. These are the names of the failed.
    pub(super) fn cut_off(&mut self, rule: &Rule) -> Vec<String> {
        let mut lost = Vec::new();
        for (at, step) in rule.steps.iter().enumerate() {
            if !self.steps[at].is_running() {
                continue;
            }
            match step.action {
                Action::Uses {
                    repeatable: true, ..
                } if !self.cancelled => {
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
